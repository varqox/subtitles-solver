use std::{
    path::Path,
    process::{Command, Output, Stdio},
};

#[derive(Debug)]
pub struct StreamInfo {
    pub codec_type: String,
    pub start_time: f64,
}

pub fn stream_info(path: &Path, stream: &str) -> anyhow::Result<StreamInfo> {
    let Output { status, stdout, .. } = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            "stream=codec_type,start_time",
            "-of",
            "default=noprint_wrappers=1",
            "--",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()?;
    if !status.success() {
        return Err(anyhow::format_err!("ffprobe failed with status: {status}"));
    }
    let mut codec_type = None;
    let mut start_time = None;
    for line in stdout.split(|&b| b == b'\n') {
        if let Some(suffix) = line.strip_prefix(b"codec_type=") {
            dbg!(std::str::from_utf8(suffix)?);
            codec_type = Some(std::str::from_utf8(suffix)?);
        } else if let Some(suffix) = line.strip_prefix(b"start_time=") {
            dbg!(std::str::from_utf8(suffix)?);
            if suffix == b"N/A" {
                start_time = Some(0.0)
            } else {
                start_time = Some(std::str::from_utf8(&suffix)?.trim().parse::<f64>()?);
            }
        }
    }
    let Some(codec_type) = codec_type else {
        return Err(anyhow::format_err!(
            "ffprobe: missing codec_type for stream {} in {:?}",
            stream,
            path
        ));
    };
    let Some(start_time) = start_time else {
        return Err(anyhow::format_err!(
            "ffprobe: missing start_time for stream {} in {:?}",
            stream,
            path
        ));
    };
    Ok(StreamInfo {
        codec_type: codec_type.to_string(),
        start_time,
    })
}

pub fn stream_packets_pts(path: &Path, stream: &str) -> anyhow::Result<Vec<f64>> {
    let Output { status, stdout, .. } = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            "packet=pts_time",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            "--",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()?;
    if !status.success() {
        return Err(anyhow::format_err!("ffprobe failed with status: {status}"));
    }
    std::str::from_utf8(&stdout)?
        .lines()
        .map(str::parse)
        .collect::<Result<Vec<f64>, _>>()
        .map_err(|e| e.into())
}
