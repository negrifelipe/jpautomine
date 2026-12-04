use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn apply_no_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = cmd;
}

#[derive(Clone, Default)]
pub struct AudioPreviewHandle {
    active: Arc<Mutex<Option<(u64, Child)>>>,
    next_id: Arc<AtomicU64>,
}

impl AudioPreviewHandle {
    pub fn allocate_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.active.lock()
            && let Some((_, mut child)) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn register(&self, id: u64, child: Child) {
        self.stop();
        if let Ok(mut guard) = self.active.lock() {
            *guard = Some((id, child));
        }
    }

    /// Polls until the registered child exits or is stopped/superseded.
    pub fn poll_until_done(&self, id: u64) {
        loop {
            {
                let Ok(mut guard) = self.active.lock() else {
                    break;
                };
                match guard.as_mut() {
                    Some((cur_id, child)) if *cur_id == id => match child.try_wait() {
                        Ok(Some(_)) | Err(_) => {
                            *guard = None;
                            break;
                        }
                        Ok(None) => {}
                    },
                    _ => break,
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
}

pub fn spawn_ffplay(
    video_path: &Path,
    start_secs: f64,
    duration_secs: f64,
) -> std::io::Result<Child> {
    let mut cmd = Command::new("ffplay");
    cmd.args([
        "-nodisp",
        "-autoexit",
        "-loglevel",
        "error",
        "-ss",
        &format!("{start_secs:.3}"),
        "-t",
        &format!("{duration_secs:.3}"),
        "-i",
    ])
    .arg(video_path)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    apply_no_window(&mut cmd);
    cmd.spawn()
}

pub fn spawn_os_wav_player(wav_path: &Path) -> std::io::Result<Child> {
    #[cfg(windows)]
    {
        let escaped = wav_path.to_string_lossy().replace('\'', "''");
        let script = format!("(New-Object Media.SoundPlayer '{escaped}').PlaySync()");
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        apply_no_window(&mut cmd);
        cmd.spawn()
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("afplay")
            .arg(wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("paplay")
            .arg(wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .or_else(|_| {
                Command::new("aplay")
                    .arg(wav_path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
            })
    }
}

pub fn open_file_externally(path: &Path) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", ""]).arg(path);
        apply_no_window(&mut cmd);
        cmd.spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}
