use super::{RefineChange, Segment, Transcript, TranscriptionHints, Word, strip_possessive};
use anyhow::{Context, Result, bail, ensure};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

const MAGIC: [u8; 4] = *b"LFNG";
const FORMAT_VERSION: u32 = 1;
const HEADER_BYTES: u64 = 24;
const MAX_VOCAB_SIZE: usize = (1 << 17) - 1;

const BIGRAM_KEY_SHIFT: u32 = 30;
const BIGRAM_PROB_SHIFT: u32 = 15;
const BIGRAM_FIELD_MASK: u64 = (1 << 15) - 1;
const BIGRAM_BOW_BIAS: f32 = 16.384;

const TRIGRAM_KEY_SHIFT: u32 = 13;
const TRIGRAM_PROB_MASK: u64 = (1 << 13) - 1;
const TRIGRAM_PROB_SCALE: f32 = 500.0;

const UNIGRAM_SCALE: f32 = 1000.0;
const DEFAULT_OOV_LOG10: f32 = -8.0;

#[derive(Clone, Copy, Debug)]
pub struct ContextScore {
    pub log10_prob: f32,
    /// Number of scored terms that matched an explicit 2-gram or 3-gram entry.
    pub context_hits: usize,
    pub all_in_vocab: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct CollocationQuery<'a> {
    pub left: Option<&'a str>,
    pub orig: &'a str,
    pub cand: &'a str,
    pub right: Option<&'a str>,
}

/// Compact disk-backed English 3-gram Kneser-Ney backoff scorer (`LFNG` v1).
///
/// Only the vocabulary (~0.6 MB) and unigram table (~0.3 MB) live in RAM;
/// sorted 2-gram and 3-gram tables are binary-searched directly on disk.
pub struct NgramScorer {
    vocab_bytes: Vec<u8>,
    vocab_offsets: Vec<u32>,
    unigrams: Vec<u32>,
    bigram_offset: u64,
    bigram_count: u64,
    trigram_offset: u64,
    trigram_count: u64,
    bos_id: Option<u32>,
    eos_id: Option<u32>,
    unk_prob: f32,
    file: RefCell<File>,
}

enum ArpaSection {
    Header,
    Unigrams,
    Bigrams,
    Trigrams,
    Other,
}

/// Compiles a standard text ARPA 3-gram language model into a compact sorted
/// binary index (`LFNG` v1) suitable for fast low-memory lookup.
pub fn compile_arpa(mut reader: impl BufRead, output: &Path) -> Result<()> {
    let mut section = ArpaSection::Header;
    let mut raw_unigrams: Vec<(String, f32, f32)> = Vec::new();
    let mut vocab_map: HashMap<String, u32> = HashMap::new();
    let mut bigrams: Vec<u64> = Vec::new();
    let mut trigrams: Vec<u64> = Vec::new();
    let mut line = String::new();

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(next_section) = parse_section_header(trimmed) {
            if matches!(next_section, ArpaSection::Bigrams | ArpaSection::Trigrams)
                && vocab_map.is_empty()
            {
                vocab_map = finalize_vocab(&mut raw_unigrams)?;
            }
            section = next_section;
            continue;
        }
        match section {
            ArpaSection::Unigrams => parse_unigram_line(trimmed, &mut raw_unigrams),
            ArpaSection::Bigrams => parse_bigram_line(trimmed, &vocab_map, &mut bigrams),
            ArpaSection::Trigrams => parse_trigram_line(trimmed, &vocab_map, &mut trigrams),
            ArpaSection::Header | ArpaSection::Other => {}
        }
    }

    if vocab_map.is_empty() {
        finalize_vocab(&mut raw_unigrams)?;
    }
    ensure!(!raw_unigrams.is_empty(), "ARPA file is missing 1-grams data");

    bigrams.sort_unstable();
    bigrams.dedup_by_key(|entry| *entry >> BIGRAM_KEY_SHIFT);
    trigrams.sort_unstable();
    trigrams.dedup_by_key(|entry| *entry >> TRIGRAM_KEY_SHIFT);

    write_binary_index(output, &raw_unigrams, &bigrams, &trigrams)
}

fn parse_section_header(line: &str) -> Option<ArpaSection> {
    match line {
        "\\1-grams:" => Some(ArpaSection::Unigrams),
        "\\2-grams:" => Some(ArpaSection::Bigrams),
        "\\3-grams:" => Some(ArpaSection::Trigrams),
        "\\end\\" => Some(ArpaSection::Other),
        _ if line.starts_with('\\') && line.ends_with(':') => Some(ArpaSection::Other),
        _ => None,
    }
}

fn parse_unigram_line(line: &str, out: &mut Vec<(String, f32, f32)>) {
    let mut parts = line.split('\t');
    let Some(prob_str) = parts.next() else {
        return;
    };
    let Some(word) = parts.next() else {
        return;
    };
    let Ok(prob) = prob_str.parse::<f32>() else {
        return;
    };
    if !prob.is_finite() {
        return;
    }
    let bow = parts
        .next()
        .and_then(|raw| raw.parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let lower = word.to_ascii_lowercase();
    if !lower.is_empty() && !lower.contains('\0') {
        out.push((lower, prob, bow));
    }
}

fn finalize_vocab(unigrams: &mut Vec<(String, f32, f32)>) -> Result<HashMap<String, u32>> {
    unigrams.sort_unstable_by(|a, b| {
        a.0.as_bytes()
            .cmp(b.0.as_bytes())
            .then_with(|| b.1.total_cmp(&a.1))
    });
    unigrams.dedup_by(|a, b| a.0 == b.0);
    ensure!(
        unigrams.len() <= MAX_VOCAB_SIZE,
        "ARPA vocabulary size {} exceeds 17-bit limit",
        unigrams.len()
    );
    let mut map = HashMap::with_capacity(unigrams.len());
    for (id, (word, _, _)) in unigrams.iter().enumerate() {
        map.insert(word.clone(), id as u32);
    }
    Ok(map)
}

fn parse_bigram_line(line: &str, vocab: &HashMap<String, u32>, out: &mut Vec<u64>) {
    let mut parts = line.split('\t');
    let (Some(prob_str), Some(ngram)) = (parts.next(), parts.next()) else {
        return;
    };
    let Ok(prob) = prob_str.parse::<f32>() else {
        return;
    };
    if !prob.is_finite() {
        return;
    }
    let bow = parts
        .next()
        .and_then(|raw| raw.parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let mut words = ngram.split(' ');
    let (Some(w1), Some(w2), None) = (words.next(), words.next(), words.next()) else {
        return;
    };
    let (Some(&id1), Some(&id2)) = (
        lookup_arpa_word(vocab, w1),
        lookup_arpa_word(vocab, w2),
    ) else {
        return;
    };
    out.push(pack_bigram(id1, id2, prob, bow));
}

fn parse_trigram_line(line: &str, vocab: &HashMap<String, u32>, out: &mut Vec<u64>) {
    let mut parts = line.split('\t');
    let (Some(prob_str), Some(ngram)) = (parts.next(), parts.next()) else {
        return;
    };
    let Ok(prob) = prob_str.parse::<f32>() else {
        return;
    };
    if !prob.is_finite() {
        return;
    }
    let mut words = ngram.split(' ');
    let (Some(w1), Some(w2), Some(w3), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return;
    };
    let (Some(&id1), Some(&id2), Some(&id3)) = (
        lookup_arpa_word(vocab, w1),
        lookup_arpa_word(vocab, w2),
        lookup_arpa_word(vocab, w3),
    ) else {
        return;
    };
    out.push(pack_trigram(id1, id2, id3, prob));
}

fn lookup_arpa_word<'a>(vocab: &'a HashMap<String, u32>, word: &str) -> Option<&'a u32> {
    if let Some(id) = vocab.get(word) {
        return Some(id);
    }
    vocab.get(&word.to_ascii_lowercase())
}

fn write_binary_index(
    output: &Path,
    unigrams: &[(String, f32, f32)],
    bigrams: &[u64],
    trigrams: &[u64],
) -> Result<()> {
    let vocab_bytes_len: usize = unigrams.iter().map(|(word, _, _)| word.len() + 1).sum();
    let vocab_byte_len = u32::try_from(vocab_bytes_len).context("Vocabulary table is too large")?;
    let vocab_count = u32::try_from(unigrams.len()).context("Vocabulary count exceeds limit")?;
    let bigram_count = u32::try_from(bigrams.len()).context("2-gram count exceeds limit")?;
    let trigram_count = u32::try_from(trigrams.len()).context("3-gram count exceeds limit")?;
    let mut writer = BufWriter::new(
        File::create(output).with_context(|| format!("Failed to create {}", output.display()))?,
    );
    writer.write_all(&MAGIC)?;
    writer.write_all(&FORMAT_VERSION.to_le_bytes())?;
    writer.write_all(&vocab_count.to_le_bytes())?;
    writer.write_all(&bigram_count.to_le_bytes())?;
    writer.write_all(&trigram_count.to_le_bytes())?;
    writer.write_all(&vocab_byte_len.to_le_bytes())?;

    for (word, _, _) in unigrams {
        writer.write_all(word.as_bytes())?;
        writer.write_all(&[0])?;
    }
    for &(_, prob, bow) in unigrams {
        writer.write_all(&pack_unigram(prob, bow).to_le_bytes())?;
    }
    for &entry in bigrams {
        writer.write_all(&entry.to_le_bytes())?;
    }
    for &entry in trigrams {
        writer.write_all(&entry.to_le_bytes())?;
    }
    writer.flush()?;
    Ok(())
}

struct IndexHeader {
    vocab_count: usize,
    bigram_count: u64,
    trigram_count: u64,
    vocab_byte_len: usize,
}

fn read_u32_le(header: &[u8; HEADER_BYTES as usize], offset: usize) -> u32 {
    u32::from_le_bytes([
        header[offset],
        header[offset + 1],
        header[offset + 2],
        header[offset + 3],
    ])
}

fn parse_header(header: &[u8; HEADER_BYTES as usize]) -> Result<IndexHeader> {
    if header[0..4] != MAGIC {
        bail!("Invalid N-gram index header");
    }
    let version = read_u32_le(header, 4);
    ensure!(
        version == FORMAT_VERSION,
        "Unsupported N-gram index version: {version}"
    );
    let vocab_count = read_u32_le(header, 8) as usize;
    let bigram_count = u64::from(read_u32_le(header, 12));
    let trigram_count = u64::from(read_u32_le(header, 16));
    let vocab_byte_len = read_u32_le(header, 20) as usize;
    ensure!(
        vocab_count > 0 && vocab_count <= MAX_VOCAB_SIZE,
        "Invalid N-gram vocabulary count"
    );
    Ok(IndexHeader {
        vocab_count,
        bigram_count,
        trigram_count,
        vocab_byte_len,
    })
}

impl NgramScorer {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file =
            File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
        let file_len = file.metadata()?.len();
        let mut raw_header = [0u8; HEADER_BYTES as usize];
        file.read_exact(&mut raw_header)?;
        let header = parse_header(&raw_header)?;

        let unigram_bytes = (header.vocab_count as u64)
            .checked_mul(4)
            .context("N-gram index header length overflow")?;
        let bigram_offset = HEADER_BYTES
            .checked_add(header.vocab_byte_len as u64)
            .and_then(|offset| offset.checked_add(unigram_bytes))
            .context("N-gram index header length overflow")?;
        let trigram_offset = header
            .bigram_count
            .checked_mul(8)
            .and_then(|bytes| bigram_offset.checked_add(bytes))
            .context("N-gram index header length overflow")?;
        let expected_len = header
            .trigram_count
            .checked_mul(8)
            .and_then(|bytes| trigram_offset.checked_add(bytes))
            .context("N-gram index header length overflow")?;
        ensure!(file_len == expected_len, "N-gram index file size mismatch");

        let mut vocab_bytes = vec![0u8; header.vocab_byte_len];
        file.read_exact(&mut vocab_bytes)?;
        let vocab_offsets = index_vocab_offsets(&vocab_bytes, header.vocab_count)?;

        let mut raw_unigrams = vec![0u8; header.vocab_count * 4];
        file.read_exact(&mut raw_unigrams)?;
        let unigrams: Vec<u32> = raw_unigrams
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect();

        let mut scorer = Self {
            vocab_bytes,
            vocab_offsets,
            unigrams,
            bigram_offset,
            bigram_count: header.bigram_count,
            trigram_offset,
            trigram_count: header.trigram_count,
            bos_id: None,
            eos_id: None,
            unk_prob: DEFAULT_OOV_LOG10,
            file: RefCell::new(file),
        };
        scorer.bos_id = scorer.word_id("<s>");
        scorer.eos_id = scorer.word_id("</s>");
        if let Some(unk) = scorer.word_id("<unk>") {
            scorer.unk_prob = unpack_unigram(scorer.unigrams[unk as usize]).0;
        }
        Ok(scorer)
    }

    pub fn contains_word(&self, word: &str) -> bool {
        self.word_id(word).is_some()
    }

    /// Scores `candidate` words surrounded by up to 2 `left` and 2 `right` context words.
    ///
    /// Both `candidate` terms and the immediately following `right` context words
    /// (whose conditioning history depends on `candidate`) are included in the sum.
    pub fn score_candidate(&self, left: &[&str], candidate: &[&str], right: &[&str]) -> ContextScore {
        let mut all_in_vocab = !candidate.is_empty();
        let left_tail = &left[left.len().saturating_sub(2)..];
        let right_head = &right[..right.len().min(2)];

        let mut ids: Vec<Option<u32>> =
            Vec::with_capacity(left_tail.len() + candidate.len() + right_head.len() + 2);
        if left_tail.is_empty() {
            ids.push(self.bos_id);
        } else {
            for &word in left_tail {
                ids.push(self.word_id(word));
            }
        }
        let cand_start = ids.len();
        for &word in candidate {
            let id = self.word_id(word);
            if id.is_none() {
                all_in_vocab = false;
            }
            ids.push(id);
        }
        if right_head.is_empty() {
            ids.push(self.eos_id);
        } else {
            for &word in right_head {
                ids.push(self.word_id(word));
            }
        }

        let mut total_log10 = 0.0f32;
        let mut context_hits = 0usize;
        let cand_end = cand_start + candidate.len();
        for pos in cand_start..ids.len() {
            let w3 = ids[pos];
            let w2 = pos.checked_sub(1).and_then(|idx| ids[idx]);
            let w1 = pos.checked_sub(2).and_then(|idx| ids[idx]);
            let min_order = min_order_overlapping_candidate(pos, cand_end);
            let (prob, matched_order) = self.trigram_prob(w1, w2, w3);
            total_log10 += prob;
            if matched_order >= min_order {
                context_hits += 1;
            }
        }

        ContextScore {
            log10_prob: total_log10,
            context_hits,
            all_in_vocab,
        }
    }

    /// Returns the log10 gain from a direct content-word bigram collocation
    /// (e.g. `biking accident` where `viking accident` misses) over backoff.
    pub fn content_collocation_gain(&self, query: CollocationQuery<'_>) -> f32 {
        let (Some(orig_id), Some(cand_id)) = (self.word_id(query.orig), self.word_id(query.cand))
        else {
            return 0.0;
        };
        let mut best_gain = 0.0f32;
        if let Some(right) = query.right.filter(|w| is_content_word(w))
            && let Some(right_id) = self.word_id(right)
            && self.lookup_bigram(orig_id, right_id).is_none()
            && let Some((cand_p, _)) = self.lookup_bigram(cand_id, right_id)
        {
            let (orig_p, _) = self.bigram_prob(Some(orig_id), right_id);
            best_gain = best_gain.max(cand_p - orig_p);
        }
        if let Some(left) = query.left.filter(|w| is_content_word(w))
            && let Some(left_id) = self.word_id(left)
            && self.lookup_bigram(left_id, orig_id).is_none()
            && let Some((cand_p, _)) = self.lookup_bigram(left_id, cand_id)
        {
            let (orig_p, _) = self.bigram_prob(Some(left_id), orig_id);
            best_gain = best_gain.max(cand_p - orig_p);
        }
        best_gain
    }

    fn word_id(&self, word: &str) -> Option<u32> {
        let needle = word.as_bytes();
        let mut lo = 0usize;
        let mut hi = self.unigrams.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let entry = self.vocab_slice(mid);
            match entry.cmp(needle) {
                std::cmp::Ordering::Equal => return Some(mid as u32),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    fn vocab_slice(&self, id: usize) -> &[u8] {
        let start = self.vocab_offsets[id] as usize;
        let end = self.vocab_offsets[id + 1] as usize - 1;
        &self.vocab_bytes[start..end]
    }

    fn trigram_prob(&self, w1: Option<u32>, w2: Option<u32>, w3: Option<u32>) -> (f32, u8) {
        let Some(id3) = w3 else {
            return (self.unk_prob, 0);
        };
        if let (Some(id1), Some(id2)) = (w1, w2) {
            if let Some(prob3) = self.lookup_trigram(id1, id2, id3) {
                return (prob3, 3);
            }
            let bow12 = self.lookup_bigram(id1, id2).map_or(0.0, |(_, bow)| bow);
            let (prob2, order2) = self.bigram_prob(Some(id2), id3);
            return (bow12 + prob2, order2);
        }
        self.bigram_prob(w2, id3)
    }

    fn bigram_prob(&self, w2: Option<u32>, id3: u32) -> (f32, u8) {
        if let Some(id2) = w2 {
            if let Some((prob2, _)) = self.lookup_bigram(id2, id3) {
                return (prob2, 2);
            }
            let (_, bow2) = unpack_unigram(self.unigrams[id2 as usize]);
            let (prob3, _) = unpack_unigram(self.unigrams[id3 as usize]);
            return (bow2 + prob3, 1);
        }
        let (prob3, _) = unpack_unigram(self.unigrams[id3 as usize]);
        (prob3, 1)
    }

    fn lookup_bigram(&self, id1: u32, id2: u32) -> Option<(f32, f32)> {
        let target_key = ((u64::from(id1)) << 17) | u64::from(id2);
        let entry = self.binary_search_u64(
            self.bigram_offset,
            self.bigram_count,
            target_key,
            BIGRAM_KEY_SHIFT,
        )?;
        Some(unpack_bigram_values(entry))
    }

    fn lookup_trigram(&self, id1: u32, id2: u32, id3: u32) -> Option<f32> {
        let target_key = ((u64::from(id1)) << 34) | ((u64::from(id2)) << 17) | u64::from(id3);
        let entry = self.binary_search_u64(
            self.trigram_offset,
            self.trigram_count,
            target_key,
            TRIGRAM_KEY_SHIFT,
        )?;
        Some(unpack_trigram_prob(entry))
    }

    fn binary_search_u64(
        &self,
        base_offset: u64,
        count: u64,
        target_key: u64,
        key_shift: u32,
    ) -> Option<u64> {
        let mut lo = 0u64;
        let mut hi = count;
        let mut buf = [0u8; 8];
        let mut file = self.file.borrow_mut();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if file.seek(SeekFrom::Start(base_offset + mid * 8)).is_err() {
                return None;
            }
            if file.read_exact(&mut buf).is_err() {
                return None;
            }
            let entry = u64::from_le_bytes(buf);
            let key = entry >> key_shift;
            match key.cmp(&target_key) {
                std::cmp::Ordering::Equal => return Some(entry),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

fn min_order_overlapping_candidate(pos: usize, cand_end: usize) -> u8 {
    if pos <= cand_end { 2 } else { 3 }
}

fn index_vocab_offsets(vocab_bytes: &[u8], expected_count: usize) -> Result<Vec<u32>> {
    let mut offsets = Vec::with_capacity(expected_count + 1);
    offsets.push(0);
    for (idx, &byte) in vocab_bytes.iter().enumerate() {
        if byte == 0 {
            offsets.push((idx + 1) as u32);
        }
    }
    ensure!(
        offsets.len() == expected_count + 1,
        "Corrupted N-gram vocabulary table"
    );
    Ok(offsets)
}

fn pack_unigram(prob: f32, bow: f32) -> u32 {
    let p = (prob * UNIGRAM_SCALE)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    let b = (bow * UNIGRAM_SCALE)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    u32::from(p as u16) | (u32::from(b as u16) << 16)
}

fn unpack_unigram(packed: u32) -> (f32, f32) {
    let p = (packed & 0xFFFF) as u16 as i16;
    let b = (packed >> 16) as u16 as i16;
    (f32::from(p) / UNIGRAM_SCALE, f32::from(b) / UNIGRAM_SCALE)
}

fn pack_bigram(id1: u32, id2: u32, prob: f32, bow: f32) -> u64 {
    let key = (u64::from(id1) << 17) | u64::from(id2);
    let p = ((-prob).clamp(0.0, 32.767) * UNIGRAM_SCALE).round() as u64;
    let b = ((bow + BIGRAM_BOW_BIAS).clamp(0.0, 32.767) * UNIGRAM_SCALE).round() as u64;
    (key << BIGRAM_KEY_SHIFT)
        | ((p & BIGRAM_FIELD_MASK) << BIGRAM_PROB_SHIFT)
        | (b & BIGRAM_FIELD_MASK)
}

fn unpack_bigram_values(packed: u64) -> (f32, f32) {
    let p = ((packed >> BIGRAM_PROB_SHIFT) & BIGRAM_FIELD_MASK) as f32;
    let b = (packed & BIGRAM_FIELD_MASK) as f32;
    (-(p / UNIGRAM_SCALE), (b / UNIGRAM_SCALE) - BIGRAM_BOW_BIAS)
}

fn pack_trigram(id1: u32, id2: u32, id3: u32, prob: f32) -> u64 {
    let key = (u64::from(id1) << 34) | (u64::from(id2) << 17) | u64::from(id3);
    let p = ((-prob).clamp(0.0, 16.382) * TRIGRAM_PROB_SCALE).round() as u64;
    (key << TRIGRAM_KEY_SHIFT) | (p & TRIGRAM_PROB_MASK)
}

fn unpack_trigram_prob(packed: u64) -> f32 {
    -((packed & TRIGRAM_PROB_MASK) as f32 / TRIGRAM_PROB_SCALE)
}

const MIN_MINIMAL_PAIR_WORD_LEN: usize = 4;
const MAX_MINIMAL_PAIR_CONFIDENCE: f32 = 0.85;
const MAX_RIGHT_CONTEXT_DROP_CONFIDENCE: f32 = 0.60;
const MIN_MINIMAL_PAIR_LOG10_MARGIN: f32 = 1.5;
const MIN_COLLOCATION_LOG10_GAIN: f32 = 1.5;
const MIN_COLLOCATION_TOTAL_DELTA: f32 = 0.30;

const CONFUSION_PAIRS: &[(u8, u8)] = &[
    (b'b', b'v'),
    (b'p', b'b'),
    (b't', b'd'),
    (b'f', b'v'),
    (b'k', b'g'),
    (b'c', b'g'),
    (b's', b'z'),
    (b'm', b'n'),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MinimalPairTrigger {
    LowSelfConfidence,
    RightContextDrop,
}

/// Refines English words whose 1-consonant phonetic minimal pair (e.g. `b↔v` lenition
/// in `Viking accident` -> `biking accident`) is overwhelmingly more probable in the
/// surrounding 3-gram sentence context.
pub fn refine_minimal_pairs(
    transcript: &mut Transcript,
    hints: &TranscriptionHints,
    scorer: &NgramScorer,
) -> Vec<RefineChange> {
    let mut protected = collect_protected_words(hints);
    protected.extend(collect_repeated_mid_sentence_caps(transcript));
    let mut changes = Vec::new();
    for segment in &mut transcript.segments {
        refine_segment_minimal_pairs(segment, &protected, scorer, &mut changes);
    }
    changes
}

fn refine_segment_minimal_pairs(
    segment: &mut Segment,
    protected: &HashSet<String>,
    scorer: &NgramScorer,
    changes: &mut Vec<RefineChange>,
) {
    let mut replacements: Vec<(usize, String, String)> = Vec::new();
    for idx in 0..segment.words.len() {
        if let Some(new_text) = find_best_minimal_pair(segment, idx, protected, scorer) {
            replacements.push((idx, segment.words[idx].text.clone(), new_text));
        }
    }

    for (idx, original, replacement) in replacements {
        segment.words[idx].text = replacement.clone();
        changes.push(RefineChange {
            original,
            replacement,
            reason: "ngram_minimal_pair",
        });
    }
}

fn minimal_pair_trigger(segment: &Segment, idx: usize) -> Option<MinimalPairTrigger> {
    let word = &segment.words[idx];
    if word.alternative.is_some() {
        return None;
    }
    let conf = word.confidence?;
    if conf < MAX_MINIMAL_PAIR_CONFIDENCE {
        return Some(MinimalPairTrigger::LowSelfConfidence);
    }
    if !ends_sentence(&word.text)
        && let Some(next) = segment.words.get(idx + 1)
        && !starts_dialogue_turn(&next.text)
        && next
            .confidence
            .is_some_and(|next_conf| next_conf < MAX_RIGHT_CONTEXT_DROP_CONFIDENCE)
    {
        return Some(MinimalPairTrigger::RightContextDrop);
    }
    None
}

fn find_best_minimal_pair(
    segment: &Segment,
    idx: usize,
    protected: &HashSet<String>,
    scorer: &NgramScorer,
) -> Option<String> {
    let trigger = minimal_pair_trigger(segment, idx)?;
    let word = &segment.words[idx];
    let (prefix, core, suffix) = split_word_affixes(&word.text);
    if core.len() < MIN_MINIMAL_PAIR_WORD_LEN
        || !core.bytes().all(|b| b.is_ascii_alphabetic())
        || is_all_caps_acronym(core)
    {
        return None;
    }
    let lower = core.to_ascii_lowercase();
    if protected.contains(&lower) || !scorer.contains_word(&lower) {
        return None;
    }
    let candidates = minimal_pair_candidates(&lower, scorer);
    if candidates.is_empty() {
        return None;
    }

    let is_mid_sentence_cap = is_mid_sentence_capitalized(segment, idx, core);
    let require_strict_collocation =
        is_mid_sentence_cap || trigger == MinimalPairTrigger::RightContextDrop;

    let (left_owned, right_owned) = sentence_context_tokens(&segment.words, idx, idx + 1);
    let left: Vec<&str> = left_owned.iter().map(String::as_str).collect();
    let right: Vec<&str> = right_owned.iter().map(String::as_str).collect();
    let baseline = scorer.score_candidate(&left, &[lower.as_str()], &right);
    let left_adj = left.last().copied();
    let right_adj = right.first().copied();

    let mut best: Option<(&str, f32)> = None;
    for cand in &candidates {
        let score = scorer.score_candidate(&left, &[cand.as_str()], &right);
        let delta = score.log10_prob - baseline.log10_prob;
        let colloc_gain = scorer.content_collocation_gain(CollocationQuery {
            left: left_adj,
            orig: &lower,
            cand,
            right: right_adj,
        });
        let passes_strict = score.context_hits > 0
            && colloc_gain >= MIN_COLLOCATION_LOG10_GAIN
            && delta >= MIN_COLLOCATION_TOTAL_DELTA;
        let passes = if require_strict_collocation {
            passes_strict
        } else {
            passes_strict || (score.context_hits > 0 && delta >= MIN_MINIMAL_PAIR_LOG10_MARGIN)
        };
        let rank = delta.max(colloc_gain);
        if passes && best.is_none_or(|(_, prev)| rank > prev) {
            best = Some((cand.as_str(), rank));
        }
    }

    let (winner, _) = best?;
    let styled = if is_mid_sentence_cap {
        winner.to_owned()
    } else {
        match_word_casing(core, winner)
    };
    Some(format!("{prefix}{styled}{suffix}"))
}

fn minimal_pair_candidates(lower: &str, scorer: &NgramScorer) -> Vec<String> {
    let bytes = lower.as_bytes();
    let mut candidates = Vec::new();
    let mut scratch = bytes.to_vec();
    for (pos, &orig_byte) in bytes.iter().enumerate() {
        for &(a, b) in CONFUSION_PAIRS {
            let alt = if orig_byte == a {
                b
            } else if orig_byte == b {
                a
            } else {
                continue;
            };
            scratch[pos] = alt;
            if let Ok(word) = std::str::from_utf8(&scratch)
                && scorer.contains_word(word)
                && !candidates.iter().any(|seen| seen == word)
            {
                candidates.push(word.to_owned());
            }
            scratch[pos] = orig_byte;
        }
    }
    candidates
}

fn sentence_context_tokens(
    words: &[Word],
    start_idx: usize,
    end_idx: usize,
) -> (Vec<String>, Vec<String>) {
    let mut left = Vec::new();
    let starts_turn = words
        .get(start_idx)
        .is_some_and(|word| starts_dialogue_turn(&word.text));
    if !starts_turn {
        let mut cursor = start_idx;
        while cursor > 0 && left.len() < 2 {
            cursor -= 1;
            let text = &words[cursor].text;
            if ends_sentence(text) {
                break;
            }
            let token = ngram_token(text);
            if !token.is_empty() {
                left.push(token);
            }
            if starts_dialogue_turn(text) {
                break;
            }
        }
        left.reverse();
    }

    let mut right = Vec::new();
    let span_ends_sentence = end_idx > start_idx
        && words
            .get(end_idx - 1)
            .is_some_and(|word| ends_sentence(&word.text));
    if span_ends_sentence {
        right.push("</s>".to_owned());
    } else {
        let mut cursor = end_idx;
        while cursor < words.len() && right.len() < 2 {
            let text = &words[cursor].text;
            if starts_dialogue_turn(text) {
                break;
            }
            let token = ngram_token(text);
            if !token.is_empty() {
                right.push(token);
            }
            if ends_sentence(text) {
                if right.len() < 2 {
                    right.push("</s>".to_owned());
                }
                break;
            }
            cursor += 1;
        }
    }

    (left, right)
}

fn ngram_token(text: &str) -> String {
    let (_, core, _) = split_word_affixes(text);
    core.to_ascii_lowercase()
}

fn split_word_affixes(text: &str) -> (&str, &str, &str) {
    let start = text
        .find(|ch: char| ch.is_alphanumeric())
        .unwrap_or(text.len());
    let rest = &text[start..];
    let end_rel = rest
        .rfind(|ch: char| ch.is_alphanumeric())
        .map_or(0, |idx| {
            idx + rest[idx..].chars().next().map_or(0, char::len_utf8)
        });
    let end = start + end_rel;
    (&text[..start], &text[start..end], &text[end..])
}

fn match_word_casing(original_core: &str, replacement: &str) -> String {
    if original_core.len() > 1
        && original_core.chars().any(char::is_alphabetic)
        && original_core
            .chars()
            .all(|ch| !ch.is_alphabetic() || ch.is_uppercase())
    {
        return replacement.to_ascii_uppercase();
    }
    let first_upper = original_core
        .chars()
        .next()
        .is_some_and(char::is_uppercase);
    if first_upper {
        let mut chars = replacement.chars();
        if let Some(first) = chars.next() {
            let mut out = String::with_capacity(replacement.len());
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
            return out;
        }
    }
    replacement.to_owned()
}

fn is_all_caps_acronym(core: &str) -> bool {
    core.len() >= 2 && core.bytes().all(|b| b.is_ascii_uppercase())
}

fn is_mid_sentence_capitalized(segment: &Segment, idx: usize, core: &str) -> bool {
    if !core.chars().next().is_some_and(char::is_uppercase) {
        return false;
    }
    let lower = core.to_ascii_lowercase();
    if matches!(lower.as_str(), "i" | "i'm" | "i'll" | "i've" | "i'd") {
        return false;
    }
    if idx == 0 || starts_dialogue_turn(&segment.words[idx].text) {
        return false;
    }
    !ends_sentence(&segment.words[idx - 1].text)
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(['"', '\'', '”', '’', ')', ']']);
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "mr." | "mrs." | "ms." | "dr." | "prof." | "sr." | "jr." | "st."
    ) {
        return false;
    }
    trimmed.ends_with(['.', '?', '!'])
}

fn starts_dialogue_turn(text: &str) -> bool {
    text.starts_with(['-', '—', '–'])
}

fn is_content_word(word: &str) -> bool {
    word.len() >= 4
        && word != "</s>"
        && !matches!(
            word,
            "that"
                | "this"
                | "with"
                | "from"
                | "they"
                | "them"
                | "their"
                | "there"
                | "here"
                | "were"
                | "have"
                | "been"
                | "will"
                | "would"
                | "could"
                | "should"
                | "about"
                | "into"
                | "over"
                | "just"
                | "like"
                | "very"
                | "some"
                | "more"
                | "what"
                | "when"
                | "where"
                | "which"
                | "your"
                | "ours"
                | "then"
                | "than"
                | "also"
                | "only"
                | "even"
                | "really"
                | "actually"
        )
}

fn collect_protected_words(hints: &TranscriptionHints) -> HashSet<String> {
    let mut set = HashSet::new();
    for term in hints.terms.iter().chain(hints.phrases.iter()) {
        for part in term.split_whitespace() {
            let token = ngram_token(part);
            if !token.is_empty() {
                set.insert(token);
            }
        }
    }
    set
}

fn collect_repeated_mid_sentence_caps(transcript: &Transcript) -> HashSet<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for segment in &transcript.segments {
        for (idx, word) in segment.words.iter().enumerate() {
            let (_, core, _) = split_word_affixes(&word.text);
            let base = strip_possessive(core);
            if is_mid_sentence_capitalized(segment, idx, base) {
                *counts.entry(base.to_ascii_lowercase()).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .filter_map(|(word, count)| (count >= 2).then_some(word))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Cursor,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    const MINI_ARPA: &str = r#"
\data\
ngram 1=11
ngram 2=5
ngram 3=2

\1-grams:
-99	<s>	-0.5
-1.1	</s>
-1.6	a	-0.4
-4.2	accident	-0.1
-5.3	biking	-0.3
-3.0	like	-0.2
-2.8	said	-0.2
-2.1	that	-0.2
-5.8	viking	-0.15
-2.0	was	-0.25
-2.4	you	-0.2

\2-grams:
-1.2	was a	-0.1
-2.75	biking accident
-1.5	like a	-0.2
-4.5	a viking
-1.8	that was

\3-grams:
-2.1	like a viking
-2.0	was a biking

\end\
"#;

    static TEST_INDEX_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn build_test_scorer(arpa: &str) -> (NgramScorer, PathBuf) {
        let id = TEST_INDEX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "listenfolio-ngram-test-{}-{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let index = dir.join("mini-3gram.bin");
        compile_arpa(Cursor::new(arpa.as_bytes()), &index).unwrap();
        let scorer = NgramScorer::open(&index).unwrap();
        (scorer, dir)
    }

    fn mk_word(text: &str, conf: f32) -> Word {
        Word {
            text: text.to_owned(),
            space_before: true,
            start: Duration::ZERO,
            end: Duration::from_millis(200),
            confidence: Some(conf),
            alternative: None,
        }
    }

    fn join_segment(segment: &Segment) -> String {
        segment
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn compiles_and_scores_biking_accident_vs_like_a_viking() {
        let (scorer, dir) = build_test_scorer(MINI_ARPA);
        assert!(scorer.contains_word("biking"));
        assert!(scorer.contains_word("viking"));
        assert!(!scorer.contains_word("nvidia"));

        let biking = scorer.score_candidate(&["was", "a"], &["biking"], &["accident"]);
        let viking = scorer.score_candidate(&["was", "a"], &["viking"], &["accident"]);
        assert!(biking.all_in_vocab && viking.all_in_vocab);
        assert!(biking.context_hits >= 1);
        assert!(
            biking.log10_prob - viking.log10_prob > 2.0,
            "biking={} viking={}",
            biking.log10_prob,
            viking.log10_prob
        );

        let like_viking = scorer.score_candidate(&["like", "a"], &["viking"], &[]);
        let like_biking = scorer.score_candidate(&["like", "a"], &["biking"], &[]);
        assert!(
            like_viking.log10_prob - like_biking.log10_prob > 2.0,
            "like_viking={} like_biking={}",
            like_viking.log10_prob,
            like_biking.log10_prob
        );

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixes_mid_sentence_viking_accident_via_right_context_drop_and_lowercases() {
        let (scorer, dir) = build_test_scorer(MINI_ARPA);
        let mut transcript = Transcript {
            duration: Duration::from_secs(3),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(3),
                words: vec![
                    mk_word("You", 0.99),
                    mk_word("said", 0.98),
                    mk_word("that", 0.99),
                    mk_word("was", 0.99),
                    mk_word("a", 0.98),
                    mk_word("Viking", 0.95),
                    mk_word("accident.", 0.45),
                ],
            }],
        };

        let changes = refine_minimal_pairs(&mut transcript, &TranscriptionHints::default(), &scorer);
        assert_eq!(
            changes,
            vec![RefineChange {
                original: "Viking".into(),
                replacement: "biking".into(),
                reason: "ngram_minimal_pair",
            }]
        );
        assert_eq!(
            join_segment(&transcript.segments[0]),
            "You said that was a biking accident."
        );

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn protects_repeated_mid_sentence_capitalized_proper_nouns() {
        let (scorer, dir) = build_test_scorer(MINI_ARPA);
        let mut transcript = Transcript {
            duration: Duration::from_secs(5),
            segments: vec![
                Segment {
                    start: Duration::ZERO,
                    end: Duration::from_secs(2),
                    words: vec![
                        mk_word("He", 0.99),
                        mk_word("was", 0.99),
                        mk_word("like", 0.99),
                        mk_word("a", 0.99),
                        mk_word("Viking", 0.95),
                        mk_word("yesterday.", 0.95),
                    ],
                },
                Segment {
                    start: Duration::from_secs(2),
                    end: Duration::from_secs(5),
                    words: vec![
                        mk_word("You", 0.99),
                        mk_word("said", 0.98),
                        mk_word("that", 0.99),
                        mk_word("was", 0.99),
                        mk_word("a", 0.98),
                        mk_word("Viking", 0.95),
                        mk_word("accident.", 0.45),
                    ],
                },
            ],
        };

        let changes = refine_minimal_pairs(&mut transcript, &TranscriptionHints::default(), &scorer);
        assert!(changes.is_empty());
        assert_eq!(
            join_segment(&transcript.segments[1]),
            "You said that was a Viking accident."
        );

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn does_not_alter_like_a_viking_without_collocation_gain() {
        let (scorer, dir) = build_test_scorer(MINI_ARPA);
        let mut transcript = Transcript {
            duration: Duration::from_secs(2),
            segments: vec![Segment {
                start: Duration::ZERO,
                end: Duration::from_secs(2),
                words: vec![
                    mk_word("like", 0.99),
                    mk_word("a", 0.98),
                    mk_word("Viking", 0.55),
                ],
            }],
        };

        let changes = refine_minimal_pairs(&mut transcript, &TranscriptionHints::default(), &scorer);
        assert!(changes.is_empty());
        assert_eq!(join_segment(&transcript.segments[0]), "like a Viking");

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserves_sentence_start_capitalization_and_rejects_all_caps_acronyms() {
        let (scorer, dir) = build_test_scorer(MINI_ARPA);
        let mut transcript = Transcript {
            duration: Duration::from_secs(4),
            segments: vec![
                Segment {
                    start: Duration::ZERO,
                    end: Duration::from_secs(2),
                    words: vec![mk_word("Viking", 0.95), mk_word("accident.", 0.45)],
                },
                Segment {
                    start: Duration::from_secs(2),
                    end: Duration::from_secs(4),
                    words: vec![
                        mk_word("was", 0.99),
                        mk_word("a", 0.99),
                        mk_word("VIKING", 0.50),
                        mk_word("accident.", 0.45),
                    ],
                },
            ],
        };

        let changes = refine_minimal_pairs(&mut transcript, &TranscriptionHints::default(), &scorer);
        assert_eq!(
            changes,
            vec![RefineChange {
                original: "Viking".into(),
                replacement: "Biking".into(),
                reason: "ngram_minimal_pair",
            }]
        );
        assert_eq!(join_segment(&transcript.segments[0]), "Biking accident.");
        assert_eq!(
            join_segment(&transcript.segments[1]),
            "was a VIKING accident."
        );

        drop(scorer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn context_respects_sentence_dialogue_honorific_boundaries_and_preserves_accented_affixes() {
        let words = vec![
            mk_word("like", 0.6),
            mk_word("a", 0.6),
            mk_word("viking.", 0.6),
            mk_word("Accident", 0.6),
            mk_word("happened.", 0.6),
        ];
        let (left, right) = sentence_context_tokens(&words, 2, 3);
        assert_eq!(left, vec!["like", "a"]);
        assert_eq!(right, vec!["</s>"]);

        let dialogue = vec![
            mk_word("Hello", 0.6),
            mk_word("world", 0.6),
            mk_word("-Goodbye", 0.6),
            mk_word("friend", 0.6),
        ];
        let (left_d, right_d) = sentence_context_tokens(&dialogue, 1, 2);
        assert_eq!(left_d, vec!["hello"]);
        assert!(right_d.is_empty());
        let (left_turn, _) = sentence_context_tokens(&dialogue, 2, 3);
        assert!(left_turn.is_empty());

        let honorific = Segment {
            start: Duration::ZERO,
            end: Duration::from_millis(200),
            words: vec![mk_word("Dr.", 0.9), mk_word("Smith", 0.9)],
        };
        assert!(is_mid_sentence_capitalized(&honorific, 1, "Smith"));
        assert_eq!(split_word_affixes("“passé,”"), ("“", "passé", ",”"));
    }

    #[test]
    fn open_rejects_corrupt_oversized_header_before_allocating_vocab() {
        let dir = std::env::temp_dir().join(format!(
            "listenfolio-ngram-corrupt-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("corrupt.bin");
        let mut header = Vec::new();
        header.extend_from_slice(&MAGIC);
        header.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        header.extend_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&path, &header).unwrap();

        let result = NgramScorer::open(&path);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
