use super::DictionaryPack;
use crate::app_dirs;
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const INDEX_VERSION: &str = "v1";

#[derive(Clone, Copy)]
struct RowSpan {
    key_start: u32,
    key_end: u32,
    value_start: u32,
    value_end: u32,
}

pub(in crate::app) struct PackIndex {
    entries_blob: String,
    rows: Vec<RowSpan>,
    forms_blob: String,
    forms: Vec<RowSpan>,
}

impl PackIndex {
    pub(super) fn load(pack: DictionaryPack) -> Result<Self> {
        let dir = app_dirs::dictionaries_dir().context("Failed to locate dictionaries directory")?;
        Self::load_from_dir(pack, &dir)
    }

    pub(super) fn load_from_dir(pack: DictionaryPack, dir: &Path) -> Result<Self> {
        ensure!(is_installed_in(pack, dir), "Dictionary pack is not installed");
        let entries_blob = fs::read_to_string(data_path(pack, dir))
            .with_context(|| format!("Failed to read {} dictionary file", pack.id()))?;
        let rows = parse_tsv_spans(&entries_blob)?;
        let forms_blob = if pack.has_forms_file() {
            fs::read_to_string(forms_path(pack, dir))
                .with_context(|| format!("Failed to read {} forms file", pack.id()))?
        } else {
            String::new()
        };
        let forms = parse_tsv_spans(&forms_blob)?;
        Ok(Self {
            entries_blob,
            rows,
            forms_blob,
            forms,
        })
    }

    pub(super) fn lookup(&self, term: &str) -> Option<(&str, &str)> {
        lookup_span(&self.entries_blob, &self.rows, term)
    }

    pub(super) fn forms(&self, term: &str) -> impl Iterator<Item = &str> {
        lookup_span(&self.forms_blob, &self.forms, term)
            .map(|(_, forms)| forms)
            .into_iter()
            .flat_map(|forms| forms.split('\t'))
            .filter(|form| !form.is_empty())
    }
}

pub(super) fn is_installed(pack: DictionaryPack) -> bool {
    app_dirs::dictionaries_dir()
        .map(|dir| is_installed_in(pack, &dir))
        .unwrap_or(false)
}

fn is_installed_in(pack: DictionaryPack, dir: &Path) -> bool {
    let meta_ok = fs::read_to_string(meta_path(pack, dir))
        .map(|content| content.trim() == INDEX_VERSION)
        .unwrap_or(false);
    if !meta_ok {
        return false;
    }
    let data_ok = fs::metadata(data_path(pack, dir))
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0);
    if !data_ok {
        return false;
    }
    if pack.has_forms_file() {
        return fs::metadata(forms_path(pack, dir)).is_ok_and(|meta| meta.is_file());
    }
    true
}

pub(super) fn remove(pack: DictionaryPack) -> Result<()> {
    let dir = app_dirs::dictionaries_dir().context("Failed to locate dictionaries directory")?;
    remove_from_dir(pack, &dir)
}

fn remove_from_dir(pack: DictionaryPack, dir: &Path) -> Result<()> {
    // Remove the marker first so a partial cleanup never leaves a broken pack looking installed.
    remove_if_exists(&meta_path(pack, dir))?;
    remove_if_exists(&data_path(pack, dir))?;
    if pack.has_forms_file() {
        remove_if_exists(&forms_path(pack, dir))?;
    }
    Ok(())
}

pub(super) fn write_pack(
    pack: DictionaryPack,
    entries: &BTreeMap<String, Vec<String>>,
    forms: Option<&BTreeMap<String, Vec<String>>>,
) -> Result<()> {
    let dir = app_dirs::dictionaries_dir().context("Failed to locate dictionaries directory")?;
    write_pack_to_dir(pack, &dir, entries, forms)
}

pub(super) fn write_pack_to_dir(
    pack: DictionaryPack,
    dir: &Path,
    entries: &BTreeMap<String, Vec<String>>,
    forms: Option<&BTreeMap<String, Vec<String>>>,
) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    ensure!(!entries.is_empty(), "Dictionary index is empty");

    // Invalidate any previous marker before replacing files so partial writes never look ready.
    remove_if_exists(&meta_path(pack, dir))?;
    write_tsv_atomically(&data_path(pack, dir), entries)?;
    if pack.has_forms_file() {
        let empty = BTreeMap::new();
        write_tsv_atomically(&forms_path(pack, dir), forms.unwrap_or(&empty))?;
    }

    let mut meta =
        NamedTempFile::new_in(dir).context("Failed to create temporary dictionary version file")?;
    writeln!(meta, "{INDEX_VERSION}").context("Failed to write dictionary version marker")?;
    meta.as_file()
        .sync_all()
        .context("Failed to sync dictionary version marker")?;
    meta.persist(meta_path(pack, dir))
        .map_err(|error| error.error)
        .context("Failed to save dictionary version marker")?;
    Ok(())
}

fn write_tsv_atomically(path: &Path, rows: &BTreeMap<String, Vec<String>>) -> Result<()> {
    let dir = path.parent().context("Destination directory not found")?;
    let mut staging_file =
        NamedTempFile::new_in(dir).context("Failed to create temporary dictionary file")?;
    {
        let mut writer = BufWriter::new(staging_file.as_file_mut());
        for (word, values) in rows {
            if word.is_empty() || values.is_empty() {
                continue;
            }
            writer.write_all(word.as_bytes())?;
            for value in values {
                writer.write_all(b"\t")?;
                writer.write_all(value.as_bytes())?;
            }
            writer.write_all(b"\n")?;
        }
        writer.flush()?;
    }
    staging_file
        .as_file()
        .sync_all()
        .context("Failed to sync dictionary index file")?;
    staging_file
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to save {}", path.display()))?;
    Ok(())
}

fn parse_tsv_spans(data: &str) -> Result<Vec<RowSpan>> {
    ensure!(
        u32::try_from(data.len()).is_ok(),
        "Dictionary file exceeds index size limit"
    );
    let mut rows = Vec::new();
    let mut offset = 0usize;
    let mut previous_key: Option<&str> = None;
    for raw_line in data.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(tab) = line.find('\t')
            && tab > 0
            && tab + 1 < line.len()
        {
            let key = &line[..tab];
            if let Some(prev) = previous_key {
                ensure!(prev <= key, "Dictionary index keys are out of order");
            }
            previous_key = Some(key);
            let key_start = offset as u32;
            let key_end = (offset + tab) as u32;
            let value_start = (offset + tab + 1) as u32;
            let value_end = (offset + line.len()) as u32;
            rows.push(RowSpan {
                key_start,
                key_end,
                value_start,
                value_end,
            });
        }
        offset += raw_line.len() + 1;
    }
    Ok(rows)
}

fn lookup_span<'a>(data: &'a str, rows: &[RowSpan], term: &str) -> Option<(&'a str, &'a str)> {
    let index = rows
        .binary_search_by_key(&term, |span| {
            &data[span.key_start as usize..span.key_end as usize]
        })
        .ok()?;
    let span = rows[index];
    Some((
        &data[span.key_start as usize..span.key_end as usize],
        &data[span.value_start as usize..span.value_end as usize],
    ))
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("Failed to remove {}", path.display())),
    }
}

fn data_path(pack: DictionaryPack, dir: &Path) -> PathBuf {
    dir.join(format!("{}.tsv", pack.id()))
}

fn forms_path(pack: DictionaryPack, dir: &Path) -> PathBuf {
    dir.join(format!("{}-forms.tsv", pack.id()))
}

fn meta_path(pack: DictionaryPack, dir: &Path) -> PathBuf {
    dir.join(format!("{}.meta", pack.id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_load_and_remove_pack_round_trips() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let mut entries = BTreeMap::new();
        entries.insert(
            "headline".to_owned(),
            vec!["n. 大标题".to_owned(), "vt. 做标题".to_owned()],
        );
        let mut forms = BTreeMap::new();
        forms.insert("headlines".to_owned(), vec!["headline".to_owned()]);

        assert!(!is_installed_in(DictionaryPack::Ecdict, sandbox.path()));
        write_pack_to_dir(
            DictionaryPack::Ecdict,
            sandbox.path(),
            &entries,
            Some(&forms),
        )?;
        assert!(is_installed_in(DictionaryPack::Ecdict, sandbox.path()));

        let index = PackIndex::load_from_dir(DictionaryPack::Ecdict, sandbox.path())?;
        assert_eq!(
            index.lookup("headline"),
            Some(("headline", "n. 大标题\tvt. 做标题"))
        );
        assert_eq!(index.forms("headlines").collect::<Vec<_>>(), vec!["headline"]);

        remove_from_dir(DictionaryPack::Ecdict, sandbox.path())?;
        assert!(!is_installed_in(DictionaryPack::Ecdict, sandbox.path()));
        Ok(())
    }
}
