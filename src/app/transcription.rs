use super::{CompletedTranscription, Message};
use crate::{cuda, import};
use listenfolio_transcription::transcript::{self, Transcript, TranscriptionControl};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc::Sender},
};

pub(super) struct TranscriptionRequest {
    pub audio: Arc<import::Audio>,
    pub model_path: PathBuf,
    pub cuda_worker: Option<cuda::Worker>,
    pub control: Arc<TranscriptionControl>,
}

impl TranscriptionRequest {
    pub fn run(self, sender: &Sender<Message>) -> anyhow::Result<CompletedTranscription> {
        let (transcript, gpu) = self.recognize(sender)?;
        let transcript = match self
            .audio
            .subtitles
            .as_deref()
            .filter(|cues| !cues.is_empty())
        {
            Some(cues) => {
                log::info!(
                    target: "轉錄",
                    "已將來源字幕對齊至 Whisper 單字時間軸（{} 句）。",
                    cues.len()
                );
                import::subtitles::align_with_transcript(cues, &transcript)
            }
            None => transcript,
        };
        Ok(CompletedTranscription { transcript, gpu })
    }

    fn recognize(&self, sender: &Sender<Message>) -> anyhow::Result<(Transcript, bool)> {
        let ready = || {
            let _ = sender.send(Message::TranscriptionStarted);
        };
        let path = &self.audio.path;
        if let Some(worker) = &self.cuda_worker {
            match cuda::transcribe(worker, &self.model_path, path, &self.control, ready) {
                Ok(transcript) => return Ok((transcript, true)),
                Err(error) if self.control.cancelled() => return Err(error),
                Err(error) => {
                    self.control.set_progress(0);
                    let _ = sender.send(Message::CudaFallback(format!("{error:#}")));
                }
            }
        }
        let transcript =
            transcript::transcribe(&self.model_path, path, false, &self.control, ready)?;
        Ok((transcript, false))
    }
}
