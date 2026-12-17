use super::{AnkiSettings, CardPreset, ExportCard, escape_html, render_templates};
use anyhow::{Context, Result};
use async_zip::{Compression, ZipEntryBuilder, base::write::ZipFileWriter};
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const FIELD_NAMES: [&str; 8] = [
    "Word",
    "Headword",
    "Definition",
    "DictionarySource",
    "Sentence",
    "SentenceCloze",
    "Source",
    "Timestamp",
];

pub(super) fn write_apkg(
    destination: &Path,
    replace_existing: bool,
    settings: &AnkiSettings,
    cards: &[ExportCard],
) -> Result<usize> {
    let deck_ids = collect_deck_ids(cards);
    let target_deck_count = cards
        .iter()
        .map(|card| card.deck_name.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .len();

    let db_temp =
        tempfile::NamedTempFile::new().context("Failed to create temporary Anki database")?;
    build_sqlite_collection(db_temp.path(), settings, &deck_ids, cards)?;
    let db_bytes = fs::read(db_temp.path()).context("Failed to read temporary Anki database")?;

    let archive_bytes = package_zip(&db_bytes)?;
    write_atomic(destination, &archive_bytes, replace_existing)?;
    Ok(target_deck_count)
}

fn build_sqlite_collection(
    db_path: &Path,
    settings: &AnkiSettings,
    deck_ids: &BTreeMap<String, i64>,
    cards: &[ExportCard],
) -> Result<()> {
    let now_secs = unix_seconds();
    let now_millis = now_secs * 1000;
    let mut conn = Connection::open(db_path).context("Failed to open SQLite database")?;
    create_schema(&conn)?;

    let (front, back, css) = render_templates(settings);
    let (model_id, model_name) = derive_model_identity(settings, &front, &back, &css);
    let models_json = build_models_json(now_secs, model_id, &model_name, &front, &back, &css)?;
    let decks_json = build_decks_json(now_secs, deck_ids)?;
    let conf_json = build_conf_json(model_id)?;
    let dconf_json = build_dconf_json(now_secs)?;

    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
         VALUES (?1, ?2, ?3, ?4, 11, 0, 0, 0, ?5, ?6, ?7, ?8, '{}')",
        params![
            1_i64,
            now_secs,
            now_millis,
            now_millis,
            conf_json,
            models_json,
            decks_json,
            dconf_json,
        ],
    )?;

    {
        let mut insert_note = tx.prepare(
            "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
             VALUES (?1, ?2, ?3, ?4, -1, ?5, ?6, ?7, ?8, 0, '')",
        )?;
        let mut insert_card = tx.prepare(
            "INSERT INTO cards
             (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, lapses, left, odue, odid, flags, data)
             VALUES (?1, ?2, ?3, 0, ?4, -1, 0, 0, ?5, 0, 0, 0, 0, 0, 0, 0, 0, '{}')",
        )?;

        for (index, card) in cards.iter().enumerate() {
            let offset = index as i64;
            let note_id = now_millis + offset * 2;
            let card_id = note_id + 1;
            let deck_id = deck_ids.get(&card.deck_name).copied().unwrap_or(1);
            let fields = format_note_fields(card, settings);
            let checksum = field_checksum(&card.word);
            let tags = format_tags(&card.tags);

            insert_note.execute(params![
                note_id,
                card.guid,
                model_id,
                now_secs,
                tags,
                fields,
                card.word,
                checksum,
            ])?;
            insert_card.execute(params![card_id, note_id, deck_id, now_secs, offset + 1])?;
        }
    }

    tx.commit()?;
    Ok(())
}

fn create_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE col (
            id integer primary key,
            crt integer not null,
            mod integer not null,
            scm integer not null,
            ver integer not null,
            dty integer not null,
            usn integer not null,
            ls integer not null,
            conf text not null,
            models text not null,
            decks text not null,
            dconf text not null,
            tags text not null
        );
        CREATE TABLE notes (
            id integer primary key,
            guid text not null,
            mid integer not null,
            mod integer not null,
            usn integer not null,
            tags text not null,
            flds text not null,
            sfld integer not null,
            csum integer not null,
            flags integer not null,
            data text not null
        );
        CREATE TABLE cards (
            id integer primary key,
            nid integer not null,
            did integer not null,
            ord integer not null,
            mod integer not null,
            usn integer not null,
            type integer not null,
            queue integer not null,
            due integer not null,
            ivl integer not null,
            factor integer not null,
            reps integer not null,
            lapses integer not null,
            left integer not null,
            odue integer not null,
            odid integer not null,
            flags integer not null,
            data text not null
        );
        CREATE TABLE revlog (
            id integer primary key,
            cid integer not null,
            usn integer not null,
            ease integer not null,
            ivl integer not null,
            lastIvl integer not null,
            factor integer not null,
            time integer not null,
            type integer not null
        );
        CREATE TABLE graves (
            usn integer not null,
            oid integer not null,
            type integer not null
        );
        CREATE INDEX ix_notes_usn ON notes (usn);
        CREATE INDEX ix_cards_usn ON cards (usn);
        CREATE INDEX ix_revlog_usn ON revlog (usn);
        CREATE INDEX ix_cards_nid ON cards (nid);
        CREATE INDEX ix_cards_sched ON cards (did, queue, due);
        CREATE INDEX ix_revlog_cid ON revlog (cid);
        CREATE INDEX ix_notes_csum ON notes (csum);
        ",
    )
    .context("Failed to create Anki database schema")
}

fn collect_deck_ids(cards: &[ExportCard]) -> BTreeMap<String, i64> {
    let mut decks = BTreeMap::new();
    for card in cards {
        let mut prefix = String::new();
        for segment in card.deck_name.split("::") {
            if !prefix.is_empty() {
                prefix.push_str("::");
            }
            prefix.push_str(segment);
            if !decks.contains_key(&prefix) {
                let id = if prefix == "Default" {
                    1
                } else {
                    stable_deck_id(&prefix)
                };
                decks.insert(prefix.clone(), id);
            }
        }
    }
    decks
}

fn stable_deck_id(name: &str) -> i64 {
    let mut hasher = Sha256::new();
    hasher.update(b"listenfolio-deck-v1:");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&digest[..8]);
    let value = u64::from_le_bytes(raw) % 899_999_999_999;
    1_000_000_000_000 + value as i64
}

fn derive_model_identity(settings: &AnkiSettings, front: &str, back: &str, css: &str) -> (i64, String) {
    let mut hasher = Sha256::new();
    hasher.update(b"listenfolio-model-v2:");
    hasher.update(front.as_bytes());
    hasher.update(b"\0");
    hasher.update(back.as_bytes());
    hasher.update(b"\0");
    hasher.update(css.as_bytes());
    let digest = hasher.finalize();
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&digest[..8]);
    let value = u64::from_le_bytes(raw) % 899_999_999_999;
    let id = 1_000_000_000_000 + value as i64;
    let preset_label = match settings.preset {
        CardPreset::WordFirst => "Word",
        CardPreset::SentenceFirst => "Sentence",
        CardPreset::Cloze => "Cloze",
    };
    let short = format!("{:02x}{:02x}", digest[0], digest[1]);
    (id, format!("ListenFolio Vocabulary ({preset_label} {short})"))
}

fn build_models_json(
    now_secs: i64,
    model_id: i64,
    model_name: &str,
    front: &str,
    back: &str,
    css: &str,
) -> Result<String> {
    let fields: Vec<Value> = FIELD_NAMES
        .iter()
        .enumerate()
        .map(|(ord, name)| {
            json!({
                "name": name,
                "ord": ord,
                "sticky": false,
                "rtl": false,
                "font": "Arial",
                "size": 20,
                "media": []
            })
        })
        .collect();

    let model = json!({
        "id": model_id,
        "name": model_name,
        "type": 0,
        "mod": now_secs,
        "usn": -1,
        "sortf": 0,
        "did": 1,
        "tmpls": [{
            "name": "Card 1",
            "ord": 0,
            "qfmt": front,
            "afmt": back,
            "bqfmt": "",
            "bafmt": "",
            "did": null
        }],
        "flds": fields,
        "css": css,
        "latexPre": "",
        "latexPost": "",
        "req": [[0, "any", [0, 4, 5]]],
        "tags": [],
        "vers": []
    });

    let mut map = Map::new();
    map.insert(model_id.to_string(), model);
    serde_json::to_string(&map).context("Failed to serialize Anki card model")
}

fn build_decks_json(now_secs: i64, deck_ids: &BTreeMap<String, i64>) -> Result<String> {
    let mut map = Map::new();
    map.insert("1".to_owned(), deck_entry(1, "Default", now_secs));
    for (name, &id) in deck_ids {
        if id != 1 {
            map.insert(id.to_string(), deck_entry(id, name, now_secs));
        }
    }
    serde_json::to_string(&map).context("Failed to serialize Anki deck configuration")
}

fn deck_entry(id: i64, name: &str, now_secs: i64) -> Value {
    json!({
        "id": id,
        "name": name,
        "mod": now_secs,
        "usn": -1,
        "lrnToday": [0, 0],
        "revToday": [0, 0],
        "newToday": [0, 0],
        "timeToday": [0, 0],
        "collapsed": false,
        "browserCollapsed": false,
        "desc": "",
        "dyn": 0,
        "conf": 1,
        "extendNew": 10,
        "extendRev": 50
    })
}

fn build_conf_json(model_id: i64) -> Result<String> {
    serde_json::to_string(&json!({
        "activeDecks": [1],
        "curDeck": 1,
        "newSpread": 0,
        "collapseTime": 1200,
        "timeLim": 0,
        "estTimes": true,
        "dueCounts": true,
        "curModel": model_id.to_string(),
        "nextPos": 1,
        "sortType": "noteFld",
        "sortBackwards": false,
        "addToCur": true
    }))
    .context("Failed to serialize Anki collection configuration")
}

fn build_dconf_json(now_secs: i64) -> Result<String> {
    serde_json::to_string(&json!({
        "1": {
            "id": 1,
            "name": "Default",
            "mod": now_secs,
            "usn": 0,
            "maxTaken": 60,
            "autoplay": true,
            "timer": 0,
            "replayq": true,
            "new": {
                "bury": false,
                "delays": [1, 10],
                "initialFactor": 2500,
                "ints": [1, 4, 7],
                "order": 1,
                "perDay": 20
            },
            "rev": {
                "bury": false,
                "ease4": 1.3,
                "fuzz": 0.05,
                "ivlFct": 1,
                "maxIvl": 36500,
                "perDay": 200
            },
            "lapse": {
                "delays": [10],
                "leechAction": 0,
                "leechFails": 8,
                "minInt": 1,
                "mult": 0
            }
        }
    }))
    .context("Failed to serialize Anki deck options")
}

fn format_note_fields(card: &ExportCard, settings: &AnkiSettings) -> String {
    use std::fmt::Write as _;
    let word = escape_html(&card.word);
    let headword = card.headword.as_deref().map(escape_html).unwrap_or_default();
    let mut definition = String::new();
    for sense in &card.senses {
        let _ = write!(
            definition,
            "<div class=\"lf-sense\">{}</div>",
            escape_html(sense)
        );
    }
    let dictionary_source = card
        .dictionary_source
        .map(escape_html)
        .unwrap_or_default();
    let (sentence, sentence_cloze) = match &card.sentence {
        Some(parts) => {
            let before = escape_html(&parts.before);
            let target = escape_html(&parts.target);
            let after = escape_html(&parts.after);
            let full = if settings.highlight_word {
                format!("{before}<span class=\"lf-target\">{target}</span>{after}")
            } else {
                format!("{before}{target}{after}")
            };
            let cloze = format!("{before}<span class=\"lf-blank\">&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</span>{after}");
            (full, cloze)
        }
        None => (String::new(), String::new()),
    };
    let source = escape_html(&card.source_title);
    let timestamp = escape_html(&card.timestamp);

    [
        word,
        headword,
        definition,
        dictionary_source,
        sentence,
        sentence_cloze,
        source,
        timestamp,
    ]
    .join("\x1f")
}

fn format_tags(tags: &[String]) -> String {
    if tags.is_empty() {
        String::new()
    } else {
        format!(" {} ", tags.join(" "))
    }
}

fn field_checksum(text: &str) -> i64 {
    // Anki's collection.anki2 schema defines `notes.csum` as the first 32 bits
    // of the SHA-1 digest of the plain-text sort field (`sfld`).
    sha1_first_u32(text.as_bytes()) as i64
}

fn sha1_first_u32(data: &[u8]) -> u32 {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).next_multiple_of(64));
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (slot, word) in w.iter_mut().take(16).zip(chunk.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    state[0]
}

fn package_zip(collection_db: &[u8]) -> Result<Vec<u8>> {
    futures_lite::future::block_on(async {
        let mut writer = ZipFileWriter::new(Vec::<u8>::new());
        let db_entry = ZipEntryBuilder::new("collection.anki2".into(), Compression::Deflate);
        writer
            .write_entry_whole(db_entry, collection_db)
            .await
            .context("Failed to compress Anki database")?;
        let media_entry = ZipEntryBuilder::new("media".into(), Compression::Deflate);
        writer
            .write_entry_whole(media_entry, b"{}")
            .await
            .context("Failed to write Anki media index")?;
        let bytes = writer
            .close()
            .await
            .context("Failed to finalize .apkg archive")?;
        Ok(bytes)
    })
}

fn write_atomic(path: &Path, bytes: &[u8], replace_existing: bool) -> Result<()> {
    let result = if replace_existing {
        crate::app_dirs::write_atomic(path, bytes)
    } else {
        crate::app_dirs::write_atomic_noclobber(path, bytes)
    };
    result.with_context(|| format!("Failed to save {}", path.display()))
}

fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(1_735_689_600)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_checksum_matches_anki_sha1_vectors() {
        assert_eq!(field_checksum(""), 0xda39_a3ee_i64);
        assert_eq!(field_checksum("abc"), 0xa999_3e36_i64);
        assert_eq!(field_checksum("resilient"), 0xd196_4f12_i64);
        assert_eq!(
            field_checksum("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            0x8498_3e44_i64
        );
    }
}
