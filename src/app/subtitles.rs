use super::document::{Document, SubtitleCue};
use crate::{app_dirs, i18n::Text};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::File,
    io::Read,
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
        ExportFormat::Srt => srt(&document.cues),
    };
    match replace {
        Replace::Never => app_dirs::write_atomic_noclobber(&path, content.as_bytes())?,
        Replace::Confirmed => app_dirs::write_atomic(&path, content.as_bytes())?,
        Replace::IfUnchanged(expected) => {
            ensure!(file_digest(&path)? == *expected, Text::SubtitleChanged);
            app_dirs::write_atomic(&path, content.as_bytes())?;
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
    let mut buffer = [0u8; 8 * 1024];
    loop {
        let count = file.read(&mut buffer).context(Text::SubtitleReadFailed)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(digest.finalize().into())
}

fn srt(cues: &[SubtitleCue]) -> String {
    let mut output = String::new();
    for (index, cue) in cues.iter().enumerate() {
        let _ = write!(
            output,
            "{}\r\n{} --> {}\r\n{}\r\n\r\n",
            index + 1,
            timestamp(cue.start),
            timestamp(cue.end),
            cue.text
        );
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
    use crate::app::document::WordSpan;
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
                    alternative: None,
                }],
            }],
        });
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.srt");
        let saved = save(path.clone(), &document, ExportFormat::Srt, &Replace::Never).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Thees"));
        document.replace_word_range(WordSpan::single(0, 0), "These".into());
        let saved = saved.rewrite_subtitle(&document).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "1\r\n00:00:13,400 --> 00:00:13,620\r\nThese\r\n\r\n"
        );
        assert_eq!(document.plain_text(), "These\n");
        assert!(!document.transcript.segments[0].words[0].needs_review());
        assert_eq!(document.transcript.active_word(start), Some((0, 0)));

        std::fs::write(&path, "external edit").unwrap();
        document.replace_word_range(WordSpan::single(0, 0), "This".into());
        assert!(saved.rewrite_subtitle(&document).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
        assert_eq!(document.plain_text(), "This\n");
    }
}
