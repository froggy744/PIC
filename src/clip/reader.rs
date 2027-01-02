//! Clip reader: a clip's bytes, a part at a time, wherever the file is. A
//! clip is never read whole.
//!
//! On an SMB share the player reads through a helper process (PIC itself,
//! started with `--read-video-from-share`). Samba's library allows one call at a
//! time in a process, so a clip that took turns with a scan would stand
//! still (#240).

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};

pub trait ReadAt: Send {
    fn size(&self) -> u64;
    /// Up to `length` bytes; fewer only at the end of the file.
    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>>;
}

/// How the player gets a clip.
pub enum Input {
    File(PathBuf),
    Parts(Box<dyn ReadAt>),
}

/// Open a clip to play or picture it.
pub fn open(reference: &str) -> Result<Input> {
    #[cfg(target_os = "linux")]
    if reference.starts_with("smb://") {
        return Ok(Input::Parts(Box::new(Helper::start(reference)?)));
    }
    #[cfg(target_os = "linux")]
    if reference.starts_with("nfs://") {
        return Ok(Input::Parts(Box::new(Share::open(reference)?)));
    }
    Ok(Input::File(crate::source::materialize(reference)?))
}

/// Open a clip for a few short reads of what its file says.
pub fn open_for_details(reference: &str) -> Result<Box<dyn ReadAt>> {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(reference) {
        return Ok(Box::new(Share::open(reference)?));
    }
    Ok(Box::new(LocalFile::open(&crate::source::materialize(
        reference,
    )?)?))
}

struct LocalFile {
    file: std::fs::File,
    size: u64,
}

impl LocalFile {
    fn open(path: &std::path::Path) -> Result<Self> {
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Self { file, size })
    }
}

impl ReadAt for LocalFile {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.file.seek(SeekFrom::Start(offset))?;
        (&mut self.file)
            .take(length as u64)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

#[cfg(test)]
pub fn file_in_parts(path: &std::path::Path) -> Result<Box<dyn ReadAt>> {
    Ok(Box::new(LocalFile::open(path)?))
}

#[cfg(test)]
impl ReadAt for Vec<u8> {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        let start = (offset as usize).min(self.len());
        Ok(self[start..(start + length).min(self.len())].to_vec())
    }
}

/// A file on a share, through PIC's own sessions.
#[cfg(target_os = "linux")]
struct Share {
    uri: String,
    size: u64,
}

#[cfg(target_os = "linux")]
impl Share {
    fn open(uri: &str) -> Result<Self> {
        Ok(Self {
            uri: uri.to_owned(),
            size: crate::network_shares::stat(uri)?.size,
        })
    }
}

#[cfg(target_os = "linux")]
impl ReadAt for Share {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        crate::network_shares::read_range(&self.uri, offset, length)
    }
}

#[cfg(target_os = "linux")]
pub use helper::{serve_if_asked, Helper};

/// The helper process and its end in PIC. PIC sends an offset and a length
/// (two `u64`, little endian); the helper answers with a length and that many
/// bytes. Its first answer is the file's size. [`FAILED`] stands for an error
/// and is followed by its text. The helper ends when PIC closes the pipe,
/// also when PIC crashes.
#[cfg(target_os = "linux")]
mod helper {
    use super::*;
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

    pub const HELPER_ARGUMENT: &str = "--read-video-from-share";
    const FAILED: u64 = u64::MAX;
    const LARGEST_READ: u64 = 16 * 1024 * 1024;

    pub struct Helper {
        process: Child,
        ask: Option<ChildStdin>,
        answer: ChildStdout,
        size: u64,
    }

    impl Helper {
        pub fn start(uri: &str) -> Result<Self> {
            let mut process = Command::new(program()?)
                .arg(HELPER_ARGUMENT)
                .arg(crate::network_shares::resolved_uri(uri))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .context("the video helper did not start")?;
            let mut helper = Self {
                ask: process.stdin.take(),
                answer: process.stdout.take().context("no pipe to the helper")?,
                process,
                size: 0,
            };
            helper.size = helper.number()?;
            Ok(helper)
        }

        /// The next number, or the error the helper reports.
        fn number(&mut self) -> Result<u64> {
            let number = read_number(&mut self.answer)
                .map_err(|_| std::io::Error::other("the connection to the share was lost"))?;
            if number != FAILED {
                return Ok(number);
            }
            let length = read_number(&mut self.answer)?.min(4096);
            let mut text = Vec::new();
            (&mut self.answer).take(length).read_to_end(&mut text)?;
            // An input error: the clip itself may be fine the next time.
            Err(std::io::Error::other(String::from_utf8_lossy(&text).into_owned()).into())
        }
    }

    impl ReadAt for Helper {
        fn size(&self) -> u64 {
            self.size
        }

        fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
            let ask = self
                .ask
                .as_mut()
                .ok_or_else(|| std::io::Error::other("the helper has ended"))?;
            ask.write_all(&offset.to_le_bytes())?;
            ask.write_all(&(length as u64).to_le_bytes())?;
            ask.flush()?;
            let length = self.number()?;
            anyhow::ensure!(length <= LARGEST_READ, "unexpected answer of the helper");
            let mut bytes = vec![0; length as usize];
            self.answer.read_exact(&mut bytes)?;
            Ok(bytes)
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            // Closing the pipe ends it, unless it waits for a dead share.
            self.ask.take();
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    fn read_number(from: &mut impl Read) -> std::io::Result<u64> {
        let mut bytes = [0; 8];
        from.read_exact(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    /// PIC itself. Tests are another program: they use the built PIC.
    fn program() -> Result<PathBuf> {
        #[cfg(test)]
        return Ok(std::env::current_exe()?
            .ancestors()
            .nth(2)
            .context("no build folder")?
            .join(env!("CARGO_PKG_NAME")));
        // Still this file when an update replaced it while PIC runs.
        #[cfg(not(test))]
        Ok(PathBuf::from("/proc/self/exe"))
    }

    /// Be the helper when PIC started this process as one. Comes before
    /// anything else in `main`: no GTK, no library.
    pub fn serve_if_asked() -> bool {
        let mut arguments = std::env::args().skip(1);
        if arguments.next().as_deref() != Some(HELPER_ARGUMENT) {
            return false;
        }
        if let Some(uri) = arguments.next() {
            let _ = serve(&uri, &mut std::io::stdin(), &mut std::io::stdout());
        }
        true
    }

    fn serve(uri: &str, ask: &mut impl Read, answer: &mut impl Write) -> Result<()> {
        let fail = |answer: &mut dyn Write, error: &anyhow::Error| -> Result<()> {
            let text = error.to_string();
            answer.write_all(&FAILED.to_le_bytes())?;
            answer.write_all(&(text.len() as u64).to_le_bytes())?;
            answer.write_all(text.as_bytes())?;
            Ok(answer.flush()?)
        };
        let file = match crate::private_smb::OpenFile::open(uri) {
            Ok(file) => file,
            Err(error) => return fail(answer, &error),
        };
        answer.write_all(&file.size().to_le_bytes())?;
        answer.flush()?;
        while let Ok(offset) = read_number(ask) {
            let length = read_number(ask)?;
            anyhow::ensure!(length <= LARGEST_READ, "too much asked at once");
            match file.read_at(offset, length as usize) {
                Ok(bytes) => {
                    answer.write_all(&(bytes.len() as u64).to_le_bytes())?;
                    answer.write_all(&bytes)?;
                    answer.flush()?;
                }
                Err(error) => fail(answer, &error)?,
            }
        }
        Ok(())
    }
}
