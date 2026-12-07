use super::Document;
use crate::i18n::Text;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::File,
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ExportFormat {
    Txt,
    Srt,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Srt => "srt",
        }
    }

    pub fn for_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        [Self::Txt, Self::Srt]
            .into_iter()
            .find(|format| extension.eq_ignore_ascii_case(format.extension()))
    }
}

#[derive(Clone)]
pub(super) struct SavedExport {
    pub(super) path: PathBuf,
    format: ExportFormat,
    digest: [u8; 32],
}

impl SavedExport {
    pub(super) fn is_subtitle(&self) -> bool {
        self.format == ExportFormat::Srt
    }

    pub(super) fn rewrite_subtitle(self, document: &Document) -> Result<Self> {
        save(
            self.path,
            document,
            self.format,
            &Replace::IfUnchanged(self.digest),
        )
    }
}

pub(super) enum Replace {
    Never,
    Confirmed,
    IfUnchanged([u8; 32]),
}

pub(super) fn save(
    path: PathBuf,
    document: &Document,
    format: ExportFormat,
    replace: &Replace,
) -> Result<SavedExport> {
    let content = match format {
        ExportFormat::Txt => document.plain_text(),
        ExportFormat::Srt => srt(&document.transcript),
    };
    let parent = path.parent().context("找不到儲存目錄")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(content.as_bytes())?;
    temporary.as_file().sync_all()?;
    match replace {
        Replace::Never => {
            temporary.persist_noclobber(&path)?;
        }
        Replace::Confirmed => {
            temporary.persist(&path)?;
        }
        Replace::IfUnchanged(expected) => {
            ensure!(file_digest(&path)? == *expected, Text::SubtitleChanged);
            temporary.persist(&path)?;
        }
    }
    Ok(SavedExport {
        path,
        format,
        digest: Sha256::digest(content.as_bytes()).into(),
    })
}

fn file_digest(path: &Path) -> Result<[u8; 32]> {
    let mut file = File::open(path).context(Text::SubtitleReadFailed)?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest)?;
    Ok(digest.finalize().into())
}

fn srt(transcript: &listenfolio_transcription::transcript::Transcript) -> String {
    let mut output = String::new();
    let mut index = 1;
    for segment in &transcript.segments {
        let mut words = segment.words.as_slice();
        while let Some(first) = words.first() {
            let count = words
                .windows(2)
                .position(|pair| {
                    pair[1].start.saturating_sub(first.start) >= Duration::from_secs(6)
                        || pair[1].start.saturating_sub(pair[0].end) >= Duration::from_millis(900)
                })
                .map_or(words.len(), |index| index + 1);
            let (cue, remaining) = words.split_at(count);
            words = remaining;
            let end = cue[count - 1]
                .end
                .max(first.start + Duration::from_millis(1));
            let _ = write!(
                output,
                "{index}\r\n{} --> {}\r\n",
                timestamp(first.start),
                timestamp(end)
            );
            for (column, word) in cue.iter().enumerate() {
                if column > 0 && word.space_before {
                    output.push(' ');
                }
                output.push_str(&word.text);
            }
            output.push_str("\r\n\r\n");
            index += 1;
        }
    }
    output
}

fn timestamp(time: Duration) -> String {
    let seconds = time.as_secs();
    format!(
        "{:02}:{:02}:{:02},{:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        time.subsec_millis()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use listenfolio_transcription::transcript::{Segment, Transcript, Word};

    #[test]
    fn rewrites_subtitles_and_preserves_cue_timestamps() {
        let start = Duration::from_millis(13400);
        let end = Duration::from_millis(13620);
        let mut document = Document::new(Transcript {
            duration: Duration::from_secs(20),
            segments: vec![Segment {
                start,
                end,
                words: vec![Word {
                    text: "Thees".into(),
                    space_before: false,
                    start,
                    end,
                    confidence: Some(0.4),
                }],
            }],
        });
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.srt");
        let saved = save(path.clone(), &document, ExportFormat::Srt, &Replace::Never).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Thees"));
        document.replace_word(0, 0, "These".into());
        let saved = saved.rewrite_subtitle(&document).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "1\r\n00:00:13,400 --> 00:00:13,620\r\nThese\r\n\r\n"
        );
        assert_eq!(document.plain_text(), "These\n");
        assert!(!document.transcript.segments[0].words[0].needs_review());
        assert_eq!(document.transcript.active_word(start), Some((0, 0)));

        std::fs::write(&path, "外部改動").unwrap();
        document.replace_word(0, 0, "This".into());
        assert!(saved.rewrite_subtitle(&document).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "外部改動");
        assert_eq!(document.plain_text(), "This\n");
    }
}
