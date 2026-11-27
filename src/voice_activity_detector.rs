use std::{
    io::{BufReader, Read},
    range::Range,
    path::Path,
    process::{Command, Stdio},
};

const SAMPLE_RATE_HZ: usize = 16_000;
const SAMPLES_PER_FRAME: usize = 256; // 16 ms @ 16 kHz, required by earshot

const fn millis_to_samples(millis: usize) -> usize {
    SAMPLE_RATE_HZ * millis / 1000
}

pub fn detect_voice_activity(
    path: &Path,
    stream: &str,
    time_starts_at: f64,
) -> anyhow::Result<Vec<Range<f64>>> {
    let mut child = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-map", &format!("0:{}", stream)])
        .args(["-vn", "-ac", "1", "-ar", "16000"])
        .args(["-c:a", "pcm_s32le", "-f", "s32le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;

    let mut speech_iterator = SpeechIterator::new(
        VadFrameIter::new(BufReader::with_capacity(
            64 << 10,
            child.stdout.take().unwrap(),
        )),
        SpeechDetectionConfig::default(),
    );

    let mut res = Vec::new();
    while let Some(Range { start, end }) = speech_iterator.next().transpose()? {
        res.push(Range {
            start: start + time_starts_at,
            end: end + time_starts_at,
        })
    }

    let status = child.wait()?;
    if !status.success() {
        return Err(anyhow::format_err!("ffmpeg failed with status: {status}"));
    }

    Ok(res)
}

type FrameBytes = [u8; SAMPLES_PER_FRAME * 4];

struct FrameBytesReader<R: Read> {
    frame_bytes: FrameBytes,
    reader: R,
}

impl<R: Read> FrameBytesReader<R> {
    fn new(reader: R) -> Self {
        Self {
            frame_bytes: [0; SAMPLES_PER_FRAME * 4],
            reader,
        }
    }

    /// Returns number of bytes read.
    fn read(&mut self) -> std::io::Result<usize> {
        let mut filled = 0;
        while filled < self.frame_bytes.len() {
            match self.reader.read(&mut self.frame_bytes[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(filled)
    }
}

struct FrameReader<R: Read> {
    samples: [f32; SAMPLES_PER_FRAME],
    frame_bytes_reader: FrameBytesReader<R>,
}

impl<R: Read> FrameReader<R> {
    fn new(pcm_s32le_reader: R) -> Self {
        Self {
            samples: [0.0; SAMPLES_PER_FRAME],
            frame_bytes_reader: FrameBytesReader::new(pcm_s32le_reader),
        }
    }

    fn s32le_to_f32(bytes: [u8; 4]) -> f32 {
        const SCALE: f32 = 1.0 / 2147483648.0; // 2**-31
        // i32::MIN maps exactly to -1.0
        // i32::MAX as f32 rounds up to 2**31 which maps exactly to 1.0
        i32::from_le_bytes(bytes) as f32 * SCALE
    }

    fn read(&mut self) -> std::io::Result<usize> {
        match self.frame_bytes_reader.read()? {
            0 => Ok(0),
            filled if filled % 4 == 0 => {
                let n = filled / 4;
                for (sample, bytes) in self.samples[..n]
                    .iter_mut()
                    .zip(self.frame_bytes_reader.frame_bytes.as_chunks::<4>().0)
                {
                    *sample = Self::s32le_to_f32(*bytes);
                }
                // Fill the remaining samples with 0
                self.samples[n..].fill(0.0);
                Ok(n)
            }
            filled => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Invalid s32le PCM stream: EOF after reading {} bytes that is not a multiple of 4 bytes",
                    filled
                ),
            )),
        }
    }
}

#[derive(Clone, Copy)]
struct VadFrame {
    score: f32, // [0.0; 1.0]
    beg_sample: usize,
    end_sample: usize,
}

struct VadFrameIter<R: Read> {
    frame_reader: FrameReader<R>,
    detector: earshot::Detector,
    next_end_sample: usize,
}

impl<R: Read> VadFrameIter<R> {
    fn new(pcm_s32le_reader: R) -> Self {
        Self {
            frame_reader: FrameReader::new(pcm_s32le_reader),
            detector: earshot::Detector::default(),
            next_end_sample: SAMPLES_PER_FRAME,
        }
    }
}

impl<R: Read> Iterator for VadFrameIter<R> {
    type Item = std::io::Result<VadFrame>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next_end_sample == 0 {
            return None;
        }
        match self.frame_reader.read() {
            Ok(0) => {
                self.next_end_sample = 0;
                None
            }
            Ok(n) => {
                let score = self.detector.predict_f32(&self.frame_reader.samples);
                let beg_sample = self.next_end_sample - SAMPLES_PER_FRAME;
                let end_sample = self.next_end_sample - SAMPLES_PER_FRAME + n;
                if n != SAMPLES_PER_FRAME {
                    self.next_end_sample = 0;
                } else {
                    self.next_end_sample += SAMPLES_PER_FRAME;
                }
                Some(Ok(VadFrame {
                    score,
                    beg_sample,
                    end_sample,
                }))
            }
            Err(e) => {
                self.next_end_sample = 0;
                Some(Err(e))
            }
        }
    }
}

struct SpeechDetectionConfig {
    enter_threshold: f32, // [0.0; 1.0]
    exit_threshold: f32,  // [0.0; 1.0]
    max_midspeech_silence_samples: usize,
    min_speech_samples: usize,
}

impl Default for SpeechDetectionConfig {
    fn default() -> Self {
        Self {
            enter_threshold: 0.55,
            exit_threshold: 0.5,
            max_midspeech_silence_samples: millis_to_samples(200),
            min_speech_samples: millis_to_samples(200),
        }
    }
}

struct SpeechIterator<VadIter> {
    vad_frame_iter: VadIter,
    cfg: SpeechDetectionConfig,
}

impl<VadIter: Iterator<Item = std::io::Result<VadFrame>>> SpeechIterator<VadIter> {
    fn new(vad_frame_iter: VadIter, cfg: SpeechDetectionConfig) -> Self {
        assert!(cfg.enter_threshold >= cfg.exit_threshold);
        Self {
            vad_frame_iter,
            cfg,
        }
    }

    fn sample_to_time(sample: usize) -> f64 {
        sample as f64 / SAMPLE_RATE_HZ as f64
    }

    fn next_speech(&mut self) -> std::io::Result<Option<Range<f64>>> {
        Ok(Some(loop {
            // Skip frames until we detect strong-enough voice.
            let start_frame = loop {
                match self.vad_frame_iter.next().transpose()? {
                    None => return Ok(None),
                    Some(vad_frame) if vad_frame.score >= self.cfg.enter_threshold => {
                        break vad_frame;
                    }
                    Some(_) => continue,
                }
            };
            // Speech started, continue until we have too long mid-speech silence
            let mut last_voiced_frame = start_frame;
            let eof = loop {
                let Some(vad_frame) = self.vad_frame_iter.next().transpose()? else {
                    break true;
                };
                if vad_frame.score >= self.cfg.exit_threshold {
                    last_voiced_frame = vad_frame;
                } else if vad_frame.end_sample - last_voiced_frame.end_sample
                    > self.cfg.max_midspeech_silence_samples
                {
                    break false; // Too long silence
                }
            };

            let start = start_frame.beg_sample;
            let end = last_voiced_frame.end_sample;
            if end - start >= self.cfg.min_speech_samples {
                break Range {
                    start: Self::sample_to_time(start),
                    end: Self::sample_to_time(end),
                };
            }
            // Too short speech fragment
            if eof {
                return Ok(None);
            }
        }))
    }
}

impl<VadIter: Iterator<Item = std::io::Result<VadFrame>>> Iterator for SpeechIterator<VadIter> {
    type Item = std::io::Result<Range<f64>>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_speech().transpose()
    }
}
