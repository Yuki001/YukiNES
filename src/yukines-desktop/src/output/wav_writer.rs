use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, JoinHandle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub rate: u32,
    pub channels: u16,
}

impl AudioFormat {
    pub fn new(rate: i32, stereo: bool) -> Self {
        Self {
            rate: rate as u32,
            channels: if stereo { 2 } else { 1 },
        }
    }

    pub fn frames_to_bytes(self, frames: usize) -> usize {
        frames * usize::from(self.channels) * 2
    }
}

pub struct WavWriter {
    tx: SyncSender<Vec<i16>>,
    join: JoinHandle<io::Result<()>>,
    pub format: AudioFormat,
}

impl WavWriter {
    pub fn start(path: &Path, format: AudioFormat) -> io::Result<Self> {
        if !(1..=2).contains(&format.channels) || !(8_000..=192_000).contains(&format.rate) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Unsupported WAV format",
            ));
        }
        let file = File::create(path)?;
        let (tx, rx) = mpsc::sync_channel::<Vec<i16>>(120);
        let join = thread::Builder::new()
            .name("yukines-wav-writer".into())
            .spawn(move || {
                let mut file = BufWriter::new(file);
                write_header(&mut file, format, 0)?;
                let mut len = 0u32;
                let mut bytes = Vec::new();
                let result = (|| {
                    for samples in rx {
                        bytes.clear();
                        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
                        let next = len
                            .checked_add(bytes.len() as u32)
                            .filter(|&n| n <= u32::MAX - 36)
                            .ok_or_else(|| io::Error::other("WAV reached the RIFF size limit"))?;
                        file.write_all(&bytes)?;
                        len = next;
                    }
                    Ok(())
                })();
                finish(file, format, len)?;
                result
            })?;
        Ok(Self { tx, join, format })
    }

    pub fn append(&self, samples: &[i16]) -> Result<(), String> {
        if samples.len() % usize::from(self.format.channels) != 0 {
            return Err("WAV received a partial PCM sample frame".into());
        }
        self.tx
            .try_send(samples.to_vec())
            .map_err(|error| format!("WAV recording stopped: {error}"))
    }

    pub fn finish(self) -> Result<(), String> {
        drop(self.tx);
        self.join
            .join()
            .map_err(|_| "WAV writer panicked".to_owned())?
            .map_err(|e| e.to_string())
    }
}

fn finish(mut file: BufWriter<File>, format: AudioFormat, len: u32) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    write_header(&mut file, format, len)?;
    file.flush()?;
    file.get_ref().set_len(44 + u64::from(len))
}

fn write_header(file: &mut impl Write, format: AudioFormat, len: u32) -> io::Result<()> {
    let align = format.channels * 2;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + len).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&format.channels.to_le_bytes())?;
    file.write_all(&format.rate.to_le_bytes())?;
    file.write_all(&(format.rate * u32::from(align)).to_le_bytes())?;
    file.write_all(&align.to_le_bytes())?;
    file.write_all(&16u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&len.to_le_bytes())
}
