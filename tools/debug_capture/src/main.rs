//! Local pipe worker. The game never starts a codec or handles encoder credentials. FFmpeg's
//! Windows h264_mf encoder uses Media Foundation. The Linux developer build uses libx264.
#![forbid(unsafe_code)]
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
const FPS: u64 = 30;
const KEEP: u64 = 30 * FPS;
type Result<T> = io::Result<T>;
fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-y",
        "-threads",
        "1",
        "-filter_threads",
        "1",
    ]);
    cmd
}
fn encoder(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.args(["-c:v", "h264_mf", "-b:v", "2400k"]);
    #[cfg(not(windows))]
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "23",
        "-threads",
        "1",
    ]);
    cmd.args([
        "-pix_fmt", "yuv420p", "-g", "30", "-bf", "0", "-flags", "+cgop",
    ]);
}
struct Segment {
    file: String,
    frames: u64,
}
struct OpenSegment {
    segment: Segment,
    child: Child,
}
struct Ring {
    dir: PathBuf,
    dimensions: String,
    next: u64,
    segments: VecDeque<Segment>,
    open: Option<OpenSegment>,
    last: Vec<u8>,
    next_tick: Option<u64>,
}
impl Ring {
    fn new(dir: &Path, w: u32, h: u32) -> Self {
        Self {
            dir: dir.into(),
            dimensions: format!("{w}x{h}"),
            next: 0,
            segments: Default::default(),
            open: None,
            last: Vec::new(),
            next_tick: None,
        }
    }
    fn append(&mut self, pixels: &[u8]) -> Result<()> {
        if self.open.is_none() {
            let file = format!("seg-{}.mp4", self.next);
            self.next += 1;
            let mut cmd = ffmpeg();
            cmd.current_dir(&self.dir).args([
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
                &self.dimensions,
                "-framerate",
                "30",
                "-i",
                "pipe:0",
                "-an",
            ]);
            encoder(&mut cmd);
            let child = cmd
                .arg(&file)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()?;
            self.open = Some(OpenSegment {
                segment: Segment { file, frames: 0 },
                child,
            });
        }
        let o = self.open.as_mut().unwrap();
        o.child.stdin.as_mut().unwrap().write_all(pixels)?;
        o.segment.frames += 1;
        if o.segment.frames == FPS {
            self.close_gop()?;
        }
        Ok(())
    }
    fn close_gop(&mut self) -> Result<()> {
        if let Some(mut o) = self.open.take() {
            drop(o.child.stdin.take());
            if !o.child.wait()?.success() {
                return Err(io::Error::other("H.264 encode failed"));
            }
            self.segments.push_back(o.segment);
            let mut count = self.segments.iter().map(|s| s.frames).sum::<u64>();
            while self
                .segments
                .front()
                .is_some_and(|s| count - s.frames >= KEEP)
            {
                let old = self.segments.pop_front().unwrap();
                count -= old.frames;
                fs::remove_file(self.dir.join(old.file))?;
            }
        }
        Ok(())
    }
    fn hold_until(&mut self, tick: u64) -> Result<()> {
        if let Some(next) = self.next_tick {
            let last = std::mem::take(&mut self.last);
            for _ in 0..tick.saturating_sub(next).min(KEEP) {
                self.append(&last)?;
            }
            self.last = last;
        }
        Ok(())
    }
    fn frame(&mut self, tick: u64, rgba: &mut Vec<u8>) -> Result<()> {
        if self.next_tick.is_some_and(|n| n > tick) {
            return Ok(());
        }
        self.hold_until(tick)?;
        self.append(rgba)?;
        if self.last.len() == rgba.len() {
            std::mem::swap(&mut self.last, rgba);
        } else {
            self.last.clone_from(rgba);
        }
        self.next_tick = Some(tick + 1);
        Ok(())
    }
    fn freeze(&mut self, tick: u64, epoch: u64) -> Result<bool> {
        self.hold_until(tick)?;
        self.close_gop()?;
        self.next_tick = None; // Paused wall time never grows the movie.
        if self.segments.is_empty() {
            return Ok(false);
        }
        let mut list = fs::File::create(self.dir.join("segments.txt"))?;
        for s in &self.segments {
            writeln!(list, "file '{}'", s.file)?;
        }
        drop(list);
        let frames: u64 = self.segments.iter().map(|s| s.frames).sum();
        let mut cmd = ffmpeg();
        cmd.current_dir(&self.dir)
            .args(["-f", "concat", "-safe", "1", "-i", "segments.txt"]);
        if frames > KEEP {
            // An oldest partial GOP cannot be dropped with stream-copy at sample accuracy.
            cmd.args([
                "-vf",
                &format!("trim=start_frame={},setpts=PTS-STARTPTS", frames - KEEP),
            ]);
            encoder(&mut cmd);
        } else {
            cmd.args(["-c:v", "copy"]);
        }
        let output = format!("frozen-{epoch}.mp4");
        if !cmd
            .args(["-an", "-movflags", "+faststart", &output])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()?
            .success()
        {
            return Err(io::Error::other("H.264 bundle mux failed"));
        }
        Ok(true)
    }
}
impl Drop for Ring {
    fn drop(&mut self) {
        if let Some(mut o) = self.open.take() {
            drop(o.child.stdin.take());
            let _ = o.child.wait();
        }
    }
}
fn u64le(input: &mut impl Read) -> Result<u64> {
    let mut b = [0; 8];
    input.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 3 {
        return Err(io::Error::other(
            "usage: patina-debug-capture WIDTH HEIGHT WORK_DIRECTORY (binary stdin)",
        ));
    }
    let dimension = |a: &std::ffi::OsStr| {
        a.to_str()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|&n| (2..=8192).contains(&n) && n % 2 == 0)
            .ok_or_else(|| io::Error::other("invalid frame dimensions"))
    };
    let (w, h) = (dimension(&args[0])?, dimension(&args[1])?);
    let mut ring = Ring::new(Path::new(&args[2]), w, h);
    let mut pixels = vec![0; w as usize * h as usize * 4];
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut tag = [0];
    while input.read(&mut tag)? != 0 {
        let tick = u64le(&mut input)?;
        match tag[0] {
            b'F' => {
                input.read_exact(&mut pixels)?;
                ring.frame(tick, &mut pixels)?;
            }
            b'P' => {
                let epoch = u64le(&mut input)?;
                let written = ring.freeze(tick, epoch)?;
                writeln!(
                    output,
                    "{} {epoch}",
                    if written { "READY" } else { "EMPTY" }
                )?;
                output.flush()?;
            }
            _ => return Err(io::Error::other("invalid capture message")),
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    run()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires platform FFmpeg with h264_mf or libx264 and ffprobe"]
    fn actual_30_second_ring_has_900_frames_faststart_and_no_paused_time() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("rolling-encode-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut ring = Ring::new(&dir, 16, 16);
        let mut pixels = vec![255; 16 * 16 * 4];
        ring.frame(0, &mut pixels).unwrap();
        ring.frame(901, &mut pixels).unwrap();
        assert!(ring.freeze(902, 1).unwrap());
        assert!(ring.segments.len() <= 31);
        let probe = |epoch| {
            let file = dir.join(format!("frozen-{epoch}.mp4"));
            let bytes = fs::read(&file).unwrap();
            let atom = |t: &[u8]| bytes.windows(4).position(|s| s == t).unwrap();
            assert!(atom(b"moov") < atom(b"mdat"));
            let result = Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "stream=codec_name,nb_frames",
                    "-of",
                    "csv=p=0",
                ])
                .arg(file)
                .output()
                .unwrap();
            assert!(result.status.success());
            assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), "h264,900");
        };
        probe(1);
        ring.frame(4000, &mut pixels).unwrap();
        ring.freeze(4001, 2).unwrap();
        probe(2);
        fs::remove_dir_all(dir).unwrap();
    }
}
