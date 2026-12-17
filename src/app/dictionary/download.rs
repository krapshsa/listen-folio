use super::{DictionaryPack, PackProgress, normalize_term, store};
use crate::{
    app_dirs,
    mirror::{self, StreamDownload, VerifiedDownload},
    sync_file::SyncFile,
};
use anyhow::{Context, Result, ensure};
use async_zip::base::read1::{ZipOptions, seek::ZipArchiveReader};
use futures_lite::io::{AsyncReadExt, BufReader as AsyncBufReader};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{BufRead, BufReader, Seek},
    path::Path,
    time::Duration,
};

const WORDNET_URL: &str = "https://github.com/globalwordnet/english-wordnet/releases/download/2025-edition/english-wordnet-2025-json.zip";
const WORDNET_SHA256: &str = "7d749f6e2c39e6970e4997839dcf6e42fd281f3c2fae0171d2192bae8cfa4b51";
const WORDNET_BYTES: u64 = 9_986_555;
const WORDNET_MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;

const ECDICT_URL: &str = "https://raw.githubusercontent.com/skywind3000/ECDICT/39cfb9672c0906b63569e0453c2e6abfb9ab182a/ecdict.csv";
const ECDICT_SHA256: &str = "d1ecbdf9ee2b920afb6f430ca6b6bb9f559588cf0dff86e04bd255f9390843cc";
const ECDICT_BYTES: u64 = 66_009_548;
const ECDICT_MAX_BYTES: u64 = 96 * 1024 * 1024;

const EJDICT_URL: &str =
    "https://github.com/kujirahand/EJDict/archive/d4b521ef23575eab18dc2b5fb40e12ae12a5fc9b.zip";
const EJDICT_CONTENT_SHA256: &str =
    "c739545638a3bf63d52c9af8b18831113d63a68ca937101e195baebda6e22fa7";
const EJDICT_APPROX_BYTES: u64 = 1_959_608;
const EJDICT_MAX_BYTES: u64 = 16 * 1024 * 1024;
const EJDICT_MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;

const MAX_SENSES_PER_WORD: usize = 6;
const MAX_WORDNET_SENSES_PER_POS: usize = 3;
const DICTIONARY_READ_TIMEOUT: Duration = Duration::from_secs(45);

type TermMap = BTreeMap<String, Vec<String>>;

struct IndexedPack {
    entries: TermMap,
    forms: TermMap,
}

#[derive(Clone, Copy)]
struct ZipEntryRef {
    index: usize,
    size: u64,
}

struct WordNetZipEntries {
    synsets: Vec<ZipEntryRef>,
    entries: Vec<ZipEntryRef>,
}

pub(super) fn install(
    pack: DictionaryPack,
    mut progress: impl FnMut(PackProgress),
) -> Result<()> {
    let dir = app_dirs::dictionaries_dir().context("Failed to locate dictionaries directory")?;
    fs::create_dir_all(&dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    let staging =
        tempfile::tempdir_in(&dir).context("Failed to create temporary dictionary staging directory")?;

    match pack {
        DictionaryPack::WordNet => install_wordnet(staging.path(), &mut progress),
        DictionaryPack::Ecdict => install_ecdict(staging.path(), &mut progress),
        DictionaryPack::Ejdict => install_ejdict(staging.path(), &mut progress),
    }
}

fn install_wordnet(staging: &Path, progress: &mut impl FnMut(PackProgress)) -> Result<()> {
    log::info!(target: "Dictionary", "Downloading Open English WordNet: {WORDNET_URL}");
    let mut archive =
        tempfile::tempfile_in(staging).context("Failed to create temporary WordNet archive file")?;
    mirror::download_verified_file(
        VerifiedDownload {
            url: WORDNET_URL,
            expected_len: WORDNET_BYTES,
            expected_sha256: WORDNET_SHA256,
            log_target: "Dictionary",
        },
        &mut archive,
        &mut |downloaded| {
            progress(PackProgress::Downloading {
                downloaded,
                total: Some(WORDNET_BYTES),
            });
        },
    )
    .context("Failed to download Open English WordNet")?;
    archive.rewind()?;

    progress(PackProgress::Indexing);
    let indexed = futures_lite::future::block_on(index_wordnet_zip(archive))
        .context("Failed to parse Open English WordNet")?;
    store::write_pack(DictionaryPack::WordNet, &indexed.entries, Some(&indexed.forms))
}

fn install_ecdict(staging: &Path, progress: &mut impl FnMut(PackProgress)) -> Result<()> {
    log::info!(target: "Dictionary", "Downloading ECDICT: {ECDICT_URL}");
    let mut csv_file =
        tempfile::tempfile_in(staging).context("Failed to create temporary ECDICT file")?;
    // ECDICT CSV is served gzipped; pass known decompressed length for accurate progress.
    mirror::download_stream(
        StreamDownload {
            url: ECDICT_URL,
            known_total: Some(ECDICT_BYTES),
            byte_limit: ECDICT_MAX_BYTES,
            expected_sha256: Some(ECDICT_SHA256),
            read_timeout: DICTIONARY_READ_TIMEOUT,
        },
        &mut csv_file,
        &mut |downloaded, total| progress(PackProgress::Downloading { downloaded, total }),
    )
    .context("Failed to download ECDICT")?;
    csv_file.rewind()?;

    progress(PackProgress::Indexing);
    let indexed =
        parse_ecdict_csv(BufReader::new(csv_file)).context("Failed to parse ECDICT")?;
    store::write_pack(DictionaryPack::Ecdict, &indexed.entries, Some(&indexed.forms))
}

fn install_ejdict(staging: &Path, progress: &mut impl FnMut(PackProgress)) -> Result<()> {
    log::info!(target: "Dictionary", "Downloading EJDict-hand: {EJDICT_URL}");
    let mut archive =
        tempfile::tempfile_in(staging).context("Failed to create temporary EJDict archive file")?;
    mirror::download_stream(
        StreamDownload {
            url: EJDICT_URL,
            known_total: Some(EJDICT_APPROX_BYTES),
            byte_limit: EJDICT_MAX_BYTES,
            expected_sha256: None,
            read_timeout: DICTIONARY_READ_TIMEOUT,
        },
        &mut archive,
        &mut |downloaded, total| progress(PackProgress::Downloading { downloaded, total }),
    )
    .context("Failed to download EJDict-hand")?;
    archive.rewind()?;

    progress(PackProgress::Indexing);
    let entries = futures_lite::future::block_on(index_ejdict_zip(archive))
        .context("Failed to parse EJDict-hand")?;
    store::write_pack(DictionaryPack::Ejdict, &entries, None)
}

#[derive(Deserialize)]
struct OewnSynset {
    #[serde(default)]
    definition: Vec<String>,
}

#[derive(Deserialize)]
struct OewnSense {
    synset: String,
}

#[derive(Deserialize)]
struct OewnPosEntry {
    #[serde(default)]
    sense: Vec<OewnSense>,
    #[serde(default)]
    form: Vec<String>,
}

#[derive(Default)]
struct WordNetBuilder {
    synsets: HashMap<String, Vec<String>>,
    entries: BTreeMap<String, Vec<String>>,
    forms: BTreeMap<String, Vec<String>>,
}

impl WordNetBuilder {
    fn add_synsets_json(&mut self, bytes: &[u8]) -> Result<()> {
        let parsed: HashMap<String, OewnSynset> = serde_json::from_slice(bytes)?;
        for (id, synset) in parsed {
            if !synset.definition.is_empty() {
                self.synsets.insert(id, synset.definition);
            }
        }
        Ok(())
    }

    fn add_entries_json(&mut self, bytes: &[u8]) -> Result<()> {
        let parsed: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, OewnPosEntry>,
        > = serde_json::from_slice(bytes)?;
        for (term, parts) in parsed {
            let Some(word) = normalize_term(&term) else {
                continue;
            };
            for (pos, entry) in parts {
                self.add_pos_entry(&word, &pos, &entry);
            }
        }
        Ok(())
    }

    fn add_pos_entry(&mut self, word: &str, pos: &str, entry: &OewnPosEntry) {
        let pos_label = wordnet_pos_label(pos);
        let senses = entry
            .sense
            .iter()
            .filter_map(|sense| self.synsets.get(&sense.synset))
            .flatten()
            .map(|raw| clean_gloss(raw))
            .filter(|cleaned| !cleaned.is_empty())
            .take(MAX_WORDNET_SENSES_PER_POS);
        for cleaned in senses {
            let formatted = match pos_label {
                Some(label) => format!("{label}  {cleaned}"),
                None => cleaned,
            };
            push_unique(&mut self.entries, word, formatted, MAX_SENSES_PER_WORD * 2);
        }
        for variant in &entry.form {
            if let Some(variant_key) = normalize_term(variant)
                && variant_key != word
            {
                push_unique(&mut self.forms, &variant_key, word.to_owned(), 8);
            }
        }
    }
}

async fn index_wordnet_zip(archive: File) -> Result<IndexedPack> {
    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipArchiveReader::open_with_options(reader, ZipOptions::untrusted()).await?;
    let zip_entries = collect_wordnet_zip_entries(&zip)?;
    ensure!(
        !zip_entries.synsets.is_empty() && !zip_entries.entries.is_empty(),
        "WordNet JSON files not found in archive"
    );

    let mut builder = WordNetBuilder::default();
    for entry in zip_entries.synsets {
        let bytes = read_zip_entry(&mut zip, entry.index, entry.size, WORDNET_MAX_ENTRY_BYTES)
            .await?;
        builder.add_synsets_json(&bytes)?;
    }
    for entry in zip_entries.entries {
        let bytes = read_zip_entry(&mut zip, entry.index, entry.size, WORDNET_MAX_ENTRY_BYTES)
            .await?;
        builder.add_entries_json(&bytes)?;
    }
    Ok(IndexedPack {
        entries: builder.entries,
        forms: builder.forms,
    })
}

fn collect_wordnet_zip_entries(
    zip: &ZipArchiveReader<AsyncBufReader<SyncFile>>,
) -> Result<WordNetZipEntries> {
    let mut synsets = Vec::new();
    let mut entries = Vec::new();
    for (index, entry) in zip.cdrs().iter().enumerate() {
        let Some(path) = entry.insecure_file_name.as_str() else {
            continue;
        };
        let file_name = path.rsplit('/').next().unwrap_or(path);
        let entry_ref = ZipEntryRef {
            index,
            size: entry.uncompressed_size()?,
        };
        if is_wordnet_synset_file(file_name) {
            synsets.push(entry_ref);
        } else if is_wordnet_entries_file(file_name) {
            entries.push(entry_ref);
        }
    }
    Ok(WordNetZipEntries { synsets, entries })
}

fn is_wordnet_synset_file(file_name: &str) -> bool {
    file_name.ends_with(".json")
        && (file_name.starts_with("adj.")
            || file_name.starts_with("adv.")
            || file_name.starts_with("noun.")
            || file_name.starts_with("verb."))
}

fn is_wordnet_entries_file(file_name: &str) -> bool {
    file_name.starts_with("entries-") && file_name.ends_with(".json")
}

fn wordnet_pos_label(pos: &str) -> Option<&'static str> {
    match pos {
        "n" => Some("n."),
        "v" => Some("v."),
        "a" | "s" => Some("adj."),
        "r" => Some("adv."),
        _ => None,
    }
}

fn parse_ecdict_csv(reader: impl BufRead) -> Result<IndexedPack> {
    let mut entries: TermMap = BTreeMap::new();
    let mut forms: TermMap = BTreeMap::new();
    let mut fields = Vec::with_capacity(13);

    for (line_index, line) in reader.lines().enumerate() {
        let line = line.context("Failed to read ECDICT CSV")?;
        if line_index == 0 && line.starts_with("word,") {
            continue;
        }
        parse_csv_line(&line, &mut fields);
        let Some(word) = fields.first().and_then(|raw| normalize_term(raw)) else {
            continue;
        };
        if let Some(translation) = fields.get(3) {
            for part in translation.split("\\n") {
                let cleaned = clean_gloss(part);
                if !cleaned.is_empty() {
                    push_unique(&mut entries, &word, cleaned, MAX_SENSES_PER_WORD);
                }
            }
        }
        if let Some(exchange) = fields.get(10).filter(|s| !s.is_empty()) {
            parse_ecdict_exchange(&word, exchange, &mut forms);
        }
    }
    ensure!(!entries.is_empty(), "No valid entries found in ECDICT");
    Ok(IndexedPack { entries, forms })
}

fn parse_ecdict_exchange(word: &str, exchange: &str, forms: &mut BTreeMap<String, Vec<String>>) {
    for segment in exchange.split('/') {
        let Some((code, target)) = segment.split_once(':') else {
            continue;
        };
        let Some(target_key) = normalize_term(target).filter(|k| k != word) else {
            continue;
        };
        match code {
            // `0:<lemma>` links this inflected word to its base headword.
            "0" => push_unique(forms, word, target_key, 8),
            // Inflection codes map the inflected form back to this headword.
            "s" | "p" | "d" | "i" | "3" | "r" | "t" => {
                push_unique(forms, &target_key, word.to_owned(), 8);
            }
            _ => {}
        }
    }
}

fn parse_csv_line(line: &str, out: &mut Vec<String>) {
    out.clear();
    let bytes = line.as_bytes();
    let mut cursor = 0usize;
    while cursor <= bytes.len() {
        let field = if cursor < bytes.len() && bytes[cursor] == b'"' {
            read_quoted_csv_field(line, &mut cursor)
        } else {
            read_plain_csv_field(line, &mut cursor)
        };
        out.push(field);
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b',' {
            cursor += 1;
            if cursor == bytes.len() {
                out.push(String::new());
                break;
            }
        } else {
            break;
        }
    }
}

fn read_quoted_csv_field(line: &str, cursor: &mut usize) -> String {
    let bytes = line.as_bytes();
    *cursor += 1;
    let mut field = String::new();
    while *cursor < bytes.len() {
        if bytes[*cursor] == b'"' {
            if *cursor + 1 < bytes.len() && bytes[*cursor + 1] == b'"' {
                field.push('"');
                *cursor += 2;
            } else {
                *cursor += 1;
                break;
            }
        } else {
            let start = *cursor;
            while *cursor < bytes.len() && bytes[*cursor] != b'"' {
                *cursor += 1;
            }
            field.push_str(&line[start..*cursor]);
        }
    }
    field
}

fn read_plain_csv_field(line: &str, cursor: &mut usize) -> String {
    let bytes = line.as_bytes();
    let start = *cursor;
    while *cursor < bytes.len() && bytes[*cursor] != b',' {
        *cursor += 1;
    }
    line[start..*cursor].to_owned()
}

async fn index_ejdict_zip(archive: File) -> Result<BTreeMap<String, Vec<String>>> {
    let reader = AsyncBufReader::new(SyncFile(archive));
    let mut zip = ZipArchiveReader::open_with_options(reader, ZipOptions::untrusted()).await?;
    let mut txt_entries: Vec<(String, usize, u64)> = Vec::new();
    for (index, entry) in zip.cdrs().iter().enumerate() {
        let Some(path) = entry.insecure_file_name.as_str() else {
            continue;
        };
        let Some(name) = ejdict_src_filename(path) else {
            continue;
        };
        txt_entries.push((name.to_owned(), index, entry.uncompressed_size()?));
    }
    ensure!(
        txt_entries.len() == 26,
        "EJDict archive is missing dictionary text files"
    );
    txt_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hash = Sha256::new();
    let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, index, size) in txt_entries {
        let bytes = read_zip_entry(&mut zip, index, size, EJDICT_MAX_ENTRY_BYTES).await?;
        hash.update(name.as_bytes());
        hash.update(b"\n");
        hash.update(&bytes);
        let text = String::from_utf8(bytes).context("EJDict file is not valid UTF-8")?;
        parse_ejdict_text(&text, &mut entries);
    }

    let digest = mirror::hex_lower(&hash.finalize());
    ensure!(
        digest.eq_ignore_ascii_case(EJDICT_CONTENT_SHA256),
        "EJDict-hand content SHA-256 verification failed"
    );
    ensure!(!entries.is_empty(), "No valid entries found in EJDict-hand");
    Ok(entries)
}

fn ejdict_src_filename(path: &str) -> Option<&str> {
    let (_, rest) = path.rsplit_once("/src/")?;
    let bytes = rest.as_bytes();
    (bytes.len() == 5 && bytes[0].is_ascii_lowercase() && &bytes[1..] == b".txt").then_some(rest)
}

fn parse_ejdict_text(text: &str, entries: &mut BTreeMap<String, Vec<String>>) {
    for line in text.lines() {
        let Some((headwords, gloss)) = line.split_once('\t') else {
            continue;
        };
        let senses: Vec<String> = gloss
            .split(" / ")
            .map(clean_gloss)
            .filter(|s| !s.is_empty())
            .collect();
        if senses.is_empty() {
            continue;
        }
        for raw_word in headwords.split(',') {
            let Some(word) = normalize_term(raw_word) else {
                continue;
            };
            for sense in &senses {
                push_unique(entries, &word, sense.clone(), MAX_SENSES_PER_WORD);
            }
        }
    }
}

async fn read_zip_entry(
    zip: &mut ZipArchiveReader<AsyncBufReader<SyncFile>>,
    index: usize,
    uncompressed_size: u64,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    ensure!(
        uncompressed_size <= max_bytes,
        "Archive entry exceeds maximum allowed size"
    );
    let mut bytes = Vec::with_capacity(uncompressed_size as usize);
    let stream = zip.file(index).await?;
    stream.take(max_bytes + 1).read_to_end(&mut bytes).await?;
    ensure!(
        bytes.len() as u64 <= max_bytes,
        "Extracted entry exceeds maximum allowed size"
    );
    Ok(bytes)
}

fn clean_gloss(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, word) in text.split_whitespace().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        for ch in word.chars() {
            out.push(if ch == '’' { '\'' } else { ch });
        }
    }
    out
}

fn push_unique(map: &mut BTreeMap<String, Vec<String>>, key: &str, value: String, limit: usize) {
    if let Some(list) = map.get_mut(key) {
        if list.len() < limit && !list.iter().any(|existing| existing == &value) {
            list.push(value);
        }
    } else if limit > 0 {
        map.insert(key.to_owned(), vec![value]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ecdict_csv_with_quotes_translations_and_exchange() -> Result<()> {
        let sample = concat!(
            "word,phonetic,definition,translation,pos,collins,oxford,tag,bnc,frq,exchange,detail,audio\n",
            "headline,'hedlain,\"n. heading\",\"n. 大标题, 新闻摘要\\nvt. 为...做标题\",,3,,gk,4488,3293,s:headlines/p:headlined,,\n",
            "went,went,\"v move\",go的过去式,,,,,0,0,0:go/1:p,,\n",
        );
        let indexed = parse_ecdict_csv(sample.as_bytes())?;
        assert_eq!(
            indexed.entries.get("headline"),
            Some(&vec![
                "n. 大标题, 新闻摘要".to_owned(),
                "vt. 为...做标题".to_owned(),
            ])
        );
        assert_eq!(
            indexed.forms.get("headlines"),
            Some(&vec!["headline".to_owned()])
        );
        assert_eq!(indexed.forms.get("went"), Some(&vec!["go".to_owned()]));
        assert!(!indexed.forms.contains_key("p"));
        Ok(())
    }

    #[test]
    fn parses_ejdict_text_with_variants_and_senses() {
        let mut entries = BTreeMap::new();
        parse_ejdict_text("color, colour\t色 / 色彩 / 顔色\n", &mut entries);
        let expected = vec!["色".to_owned(), "色彩".to_owned(), "顔色".to_owned()];
        assert_eq!(entries.get("color"), Some(&expected));
        assert_eq!(entries.get("colour"), Some(&expected));
    }

    #[test]
    fn matches_ejdict_src_paths_only() {
        assert_eq!(ejdict_src_filename("EJDict-abc/src/a.txt"), Some("a.txt"));
        assert_eq!(ejdict_src_filename("EJDict-abc/src/z.txt"), Some("z.txt"));
        assert_eq!(ejdict_src_filename("EJDict-abc/src/README.md"), None);
        assert_eq!(ejdict_src_filename("EJDict-abc/other/a.txt"), None);
    }

    #[test]
    fn wordnet_builder_collects_senses_and_irregular_forms() -> Result<()> {
        let mut builder = WordNetBuilder::default();
        builder.add_synsets_json(br#"{"s1":{"definition":["move swiftly"]}}"#)?;
        builder.add_entries_json(
            br#"{"go":{"v":{"sense":[{"synset":"s1"}],"form":["went","gone"]}}}"#,
        )?;
        assert_eq!(
            builder.entries.get("go"),
            Some(&vec!["v.  move swiftly".to_owned()])
        );
        assert_eq!(builder.forms.get("went"), Some(&vec!["go".to_owned()]));
        assert_eq!(builder.forms.get("gone"), Some(&vec!["go".to_owned()]));
        Ok(())
    }

    #[test]
    #[ignore = "requires downloaded upstream fixtures in LISTENFOLIO_TEST_DICT_DIR"]
    fn indexes_real_upstream_archives_end_to_end() -> Result<()> {
        let dir_var = std::env::var("LISTENFOLIO_TEST_DICT_DIR").context(
            "set LISTENFOLIO_TEST_DICT_DIR to folder with oewn.zip, ecdict.csv, ejdict.zip",
        )?;
        let dir = Path::new(&dir_var);
        let sandbox = tempfile::tempdir()?;

        let oewn = futures_lite::future::block_on(index_wordnet_zip(File::open(
            dir.join("oewn.zip"),
        )?))?;
        store::write_pack_to_dir(
            DictionaryPack::WordNet,
            sandbox.path(),
            &oewn.entries,
            Some(&oewn.forms),
        )?;

        let ecdict = parse_ecdict_csv(BufReader::new(File::open(dir.join("ecdict.csv"))?))?;
        store::write_pack_to_dir(
            DictionaryPack::Ecdict,
            sandbox.path(),
            &ecdict.entries,
            Some(&ecdict.forms),
        )?;

        let ejdict = futures_lite::future::block_on(index_ejdict_zip(File::open(
            dir.join("ejdict.zip"),
        )?))?;
        store::write_pack_to_dir(DictionaryPack::Ejdict, sandbox.path(), &ejdict, None)?;

        let indices = [
            Some(std::sync::Arc::new(store::PackIndex::load_from_dir(
                DictionaryPack::WordNet,
                sandbox.path(),
            )?)),
            Some(std::sync::Arc::new(store::PackIndex::load_from_dir(
                DictionaryPack::Ecdict,
                sandbox.path(),
            )?)),
            Some(std::sync::Arc::new(store::PackIndex::load_from_dir(
                DictionaryPack::Ejdict,
                sandbox.path(),
            )?)),
        ];

        let tw = super::super::Entry::from_transcript(
            "software",
            super::super::DictionaryLanguage::TraditionalChinese,
            &indices,
        )
        .unwrap();
        assert!(
            tw.definition
                .as_ref()
                .unwrap()
                .senses
                .iter()
                .any(|s| s.contains("軟體"))
        );

        let ja = super::super::Entry::from_transcript(
            "headlines",
            super::super::DictionaryLanguage::Japanese,
            &indices,
        )
        .unwrap();
        assert!(ja.definition.is_some());

        let en = super::super::Entry::from_transcript(
            "defenestration",
            super::super::DictionaryLanguage::English,
            &indices,
        )
        .unwrap();
        assert!(
            en.definition
                .as_ref()
                .unwrap()
                .senses
                .iter()
                .any(|s| s.contains("window"))
        );
        Ok(())
    }
}
