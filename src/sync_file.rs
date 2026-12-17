use futures_lite::io::{AsyncRead, AsyncSeek};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    pin::Pin,
    task::{Context, Poll},
};

/// Synchronous `std::fs::File` adapter for `async_zip` under `block_on` on
/// background threads, avoiding `async_fs` blocking-pool dispatch per read.
pub(crate) struct SyncFile(pub File);

impl AsyncRead for SyncFile {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(self.0.read(buf))
    }
}

impl AsyncSeek for SyncFile {
    fn poll_seek(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        pos: SeekFrom,
    ) -> Poll<io::Result<u64>> {
        Poll::Ready(self.0.seek(pos))
    }
}

#[cfg(test)]
mod tests {
    use super::SyncFile;
    use async_zip::{
        Compression, ZipEntryBuilder,
        base::{
            read1::{ZipOptions, seek::ZipArchiveReader},
            write::ZipFileWriter,
        },
    };
    use futures_lite::io::{AsyncReadExt, BufReader};
    use std::io::Seek;

    #[test]
    fn reads_and_writes_zip_entries_through_sync_file() -> anyhow::Result<()> {
        let mut archive = tempfile::tempfile()?;
        let payload = b"listenfolio-sync-zip-payload";
        let bytes = futures_lite::future::block_on(async {
            let mut writer = ZipFileWriter::new(Vec::<u8>::new());
            let entry = ZipEntryBuilder::new("sample.txt".into(), Compression::Deflate);
            writer.write_entry_whole(entry, payload).await?;
            anyhow::Ok(writer.close().await?)
        })?;
        std::io::Write::write_all(&mut archive, &bytes)?;
        archive.rewind()?;

        let extracted = futures_lite::future::block_on(async {
            let mut zip =
                ZipArchiveReader::open_with_options(BufReader::new(SyncFile(archive)), ZipOptions::untrusted())
                    .await?;
            let mut stream = zip.file(0).await?;
            let mut out = Vec::new();
            stream.read_to_end(&mut out).await?;
            anyhow::Ok(out)
        })?;
        assert_eq!(extracted, payload);
        Ok(())
    }
}
