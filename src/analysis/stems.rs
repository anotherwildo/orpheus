//! Stem separation with Demucs, run locally. Orpheus keeps Demucs in its
//! own Python virtual environment, made on request by `setup`, and talks to
//! it through `engine/orpheus_engine.py`. Nothing is uploaded anywhere.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The engine script, built into the app so a plugin install works too.
const SCRIPT: &str = include_str!("../../engine/orpheus_engine.py");

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Accel {
    /// NVIDIA (CUDA)
    Nvidia,
    /// AMD (ROCm, Linux only)
    Amd,
    /// No GPU: works everywhere, slower (a few minutes per song)
    Cpu,
}

impl Accel {
    pub fn label(self) -> &'static str {
        match self {
            Accel::Nvidia => "NVIDIA GPU (CUDA)",
            Accel::Amd => "AMD GPU (ROCm)",
            Accel::Cpu if cfg!(target_os = "macos") => "this Mac (Apple Silicon's GPU, or the CPU)",
            Accel::Cpu => "CPU only",
        }
    }

    /// What can be picked on this system. A Mac has one build, which uses Apple
    /// Silicon's GPU by itself; PyTorch has no AMD build for Windows.
    pub fn choices() -> &'static [Accel] {
        if cfg!(target_os = "macos") {
            &[Accel::Cpu]
        } else if cfg!(windows) {
            &[Accel::Nvidia, Accel::Cpu]
        } else {
            &[Accel::Nvidia, Accel::Amd, Accel::Cpu]
        }
    }

    fn index_url(self) -> Option<&'static str> {
        // on a Mac, PyPI's PyTorch is the one to use: it runs on Apple Silicon's
        // GPU (Metal), which the engine picks automatically
        if cfg!(target_os = "macos") {
            return None;
        }
        match self {
            // PyPI's PyTorch for Windows is CPU only; on Linux it has CUDA
            Accel::Nvidia if cfg!(windows) => Some(windows_cuda_index(&nvidia_smi())),
            Accel::Nvidia => None,
            Accel::Amd => Some("https://download.pytorch.org/whl/rocm6.4"),
            Accel::Cpu => Some("https://download.pytorch.org/whl/cpu"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Model {
    /// vocals, drums, bass, guitar, piano, other
    SixStem,
    /// vocals, drums, bass, other, fine-tuned (cleaner, no guitar/piano)
    FourStemFine,
}

impl Model {
    pub fn id(self) -> &'static str {
        match self {
            Model::SixStem => "htdemucs_6s",
            Model::FourStemFine => "htdemucs_ft",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Model::SixStem => "6 stems: vocals, drums, bass, guitar, piano, other",
            Model::FourStemFine => "4 stems, cleaner: vocals, drums, bass, other",
        }
    }
}

/// What nvidia-smi says about the first card: "driver version, compute capability".
fn nvidia_smi() -> String {
    command("nvidia-smi")
        .args(["--query-gpu=driver_version,compute_cap", "--format=csv,noheader"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// PyTorch's current CUDA build, or the one for older drivers and cards (before the
/// GTX 16 and RTX 20 series).
fn windows_cuda_index(smi: &str) -> &'static str {
    let mut it = smi.lines().next().unwrap_or("").split(',').map(|x| x.trim());
    let driver: Option<u32> = it.next().and_then(|v| v.split('.').next()?.parse().ok());
    let card: Option<f32> = it.next().and_then(|v| v.parse().ok());
    if driver.is_some_and(|d| d < 580) || card.is_some_and(|c| c < 7.5) {
        "https://download.pytorch.org/whl/cu126"
    } else {
        "https://download.pytorch.org/whl/cu130"
    }
}

/// A program to run in the background: with no console window on Windows, and with
/// Python talking UTF-8 everywhere.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    c.env("PYTHONUTF8", "1").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

pub fn data_dir() -> PathBuf {
    // On Windows, the folder that stays on this computer: songs, stems and PyTorch are
    // too big for the one that roams between computers.
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("orpheus")
}

pub fn venv_dir() -> PathBuf {
    data_dir().join("engine")
}

fn venv_python() -> PathBuf {
    if cfg!(windows) {
        venv_dir().join("Scripts").join("python.exe")
    } else {
        venv_dir().join("bin").join("python")
    }
}

fn script_path() -> std::io::Result<PathBuf> {
    let p = data_dir().join("orpheus_engine.py");
    std::fs::create_dir_all(data_dir())?;
    if std::fs::read_to_string(&p).ok().as_deref() != Some(SCRIPT) {
        std::fs::write(&p, SCRIPT)?;
    }
    Ok(p)
}

/// Pythons to try, the ones Demucs is most used with first: a program and its arguments.
fn pythons() -> Vec<(String, Vec<&'static str>)> {
    if cfg!(windows) {
        // the launcher that python.org's installer adds, then whatever is on the PATH
        return ["-3.12", "-3.11", "-3.13", "-3"]
            .map(|v| ("py".to_string(), vec![v]))
            .into_iter()
            .chain([("python".to_string(), vec![])])
            .collect();
    }
    let mut dirs = vec![""];
    if cfg!(target_os = "macos") {
        // an app opened from Finder doesn't see these on its PATH
        dirs.extend(["/opt/homebrew/bin/", "/usr/local/bin/"]);
    }
    ["python3.12", "python3.11", "python3.13", "python3.14", "python3"]
        .iter()
        .flat_map(|p| dirs.iter().map(move |d| (format!("{d}{p}"), vec![])))
        .collect()
}

/// "Python 3.12.4" is new enough for PyTorch.
fn new_enough(version: &str) -> bool {
    let mut it = version.trim().trim_start_matches("Python ").split('.');
    let part = |x: Option<&str>| x.and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    (part(it.next()), part(it.next())) >= (3, 10)
}

fn system_python() -> Option<(String, Vec<&'static str>)> {
    pythons().into_iter().find(|(program, args)| {
        command(program)
            .args(args)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success() && new_enough(&String::from_utf8_lossy(&o.stdout)))
    })
}

#[derive(Clone, Debug, Default)]
pub struct EngineInfo {
    pub ok: bool,
    pub device: String,
    pub gpu: Option<String>,
    pub detail: String,
}

/// Is the engine installed and working?
pub fn check() -> EngineInfo {
    if !venv_python().exists() {
        return EngineInfo {
            detail: "Not set up yet".into(),
            ..Default::default()
        };
    }
    let script = match script_path() {
        Ok(s) => s,
        Err(e) => {
            return EngineInfo {
                detail: e.to_string(),
                ..Default::default()
            }
        }
    };
    match command(venv_python())
        .arg(script)
        .arg("check")
        .output()
    {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            match serde_json::from_str::<serde_json::Value>(text.trim()) {
                Ok(v) => EngineInfo {
                    ok: v["ok"].as_bool().unwrap_or(false),
                    device: v["device"].as_str().unwrap_or("").into(),
                    gpu: v["gpu"].as_str().map(String::from),
                    detail: v["error"].as_str().map(String::from).unwrap_or_else(|| {
                        format!(
                            "Demucs {} with PyTorch {}",
                            v["demucs"].as_str().unwrap_or("?"),
                            v["torch"].as_str().unwrap_or("?")
                        )
                    }),
                },
                Err(_) => EngineInfo {
                    detail: String::from_utf8_lossy(&o.stderr)
                        .lines()
                        .last()
                        .unwrap_or("check failed")
                        .into(),
                    ..Default::default()
                },
            }
        }
        Err(e) => EngineInfo {
            detail: e.to_string(),
            ..Default::default()
        },
    }
}

fn run_logged(cmd: &mut Command, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let err = child.stderr.take().unwrap();
    let errt = std::thread::spawn(move || {
        BufReader::new(err)
            .lines()
            .map_while(Result::ok)
            .collect::<Vec<_>>()
    });
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        log(&line);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let errs = errt.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(errs
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "failed".into()))
    }
}

/// Create the virtual environment and install PyTorch and Demucs. The
/// download is large (about 1 GB for CPU, 3 GB with CUDA).
pub fn setup(accel: Accel, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let (py, py_args) = system_python().ok_or(if cfg!(target_os = "macos") {
        "Python 3.10 or newer isn't installed. Get it from python.org, or with Homebrew: brew install python"
    } else if cfg!(windows) {
        "Python 3.10 or newer isn't installed. Get it from python.org/downloads, then try again"
    } else {
        "Python 3.10 or newer isn't installed. On Fedora: sudo dnf install python3"
    })?;
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    let had_engine = venv_python().exists();
    if !had_engine {
        log("Creating the Python environment…");
        run_logged(command(&py).args(&py_args).args(["-m", "venv"]).arg(venv_dir()), log)?;
    }
    let pip = |args: &[&str], log: &mut dyn FnMut(&str)| -> Result<(), String> {
        let mut c = command(venv_python());
        c.args(["-m", "pip", "install", "--progress-bar", "off", "--upgrade"])
            .args(args);
        run_logged(&mut c, log)
    };
    log("Updating pip…");
    pip(&["pip", "wheel"], log)?;
    if had_engine {
        // pip takes one kind of PyTorch for another (CPU for NVIDIA, say) and would keep it
        let _ = run_logged(
            command(venv_python()).args(["-m", "pip", "uninstall", "-y", "torch", "torchaudio"]),
            log,
        );
    }
    log(&format!("Installing PyTorch for {}…", accel.label()));
    let mut torch_args = vec!["torch", "torchaudio"];
    // PyTorch moves its ROCm/CUDA wheel indexes with each release; this lets
    // you point at a newer one without a new Orpheus build.
    let custom = std::env::var("ORPHEUS_TORCH_INDEX").ok();
    if let Some(url) = custom.as_deref().or(accel.index_url()) {
        torch_args.push("--index-url");
        torch_args.push(url);
    }
    pip(&torch_args, log)?;
    log("Installing Demucs…");
    pip(&["demucs==4.0.1", "soundfile", "numpy"], log)?;
    script_path().map_err(|e| e.to_string())?;
    let info = check();
    if info.ok {
        log(&format!(
            "Ready. Separation will run on {}.",
            info.gpu.clone().unwrap_or(info.device.clone())
        ));
        Ok(())
    } else {
        Err(info.detail)
    }
}

/// Split a 44.1 kHz WAV into stems; returns the stem names written as
/// `<out>/<name>.wav`. The first run downloads the model (~80–300 MB).
pub fn separate(
    input: &Path,
    out: &Path,
    model: Model,
    shifts: u32,
    progress: &mut dyn FnMut(f32, &str),
) -> Result<Vec<String>, String> {
    if !venv_python().exists() {
        return Err("Stem separation isn't set up yet. Open Settings → Stem separation.".into());
    }
    let script = script_path().map_err(|e| e.to_string())?;
    let mut c = command(venv_python());
    c.arg(script).arg("separate").arg(input).arg(out).args([
        "--model",
        model.id(),
        "--shifts",
        &shifts.max(1).to_string(),
    ]);
    let mut done = None;
    let mut err = None;
    run_logged(&mut c, &mut |line| {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("progress") => {
                if let Some(v) = it.next().and_then(|v| v.parse::<f32>().ok()) {
                    progress(v, "Separating stems");
                }
            }
            Some("device") => progress(
                0.0,
                &format!("Separating stems on {}", it.next().unwrap_or("?")),
            ),
            Some("done") => done = Some(it.map(String::from).collect::<Vec<_>>()),
            Some("error") => err = Some(line[6..].to_string()),
            _ => {}
        }
    })
    .map_err(|e| err.clone().unwrap_or(e))?;
    done.ok_or_else(|| err.unwrap_or_else(|| "Demucs stopped without writing stems".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_cuda_build_the_card_can_run() {
        let new = "https://download.pytorch.org/whl/cu130";
        let old = "https://download.pytorch.org/whl/cu126";
        assert_eq!(windows_cuda_index("581.29, 7.5\r\n"), new);
        assert_eq!(windows_cuda_index("591.10, 12.0\r\n581.29, 5.2"), new);
        assert_eq!(windows_cuda_index("581.29, 6.1"), old);
        assert_eq!(windows_cuda_index("551.86, 8.6"), old);
        assert_eq!(windows_cuda_index(""), new);
    }

    #[test]
    fn needs_python_3_10() {
        assert!(new_enough("Python 3.12.4\r\n") && new_enough("Python 3.10.0") && new_enough("Python 3.14.1"));
        assert!(!new_enough("Python 3.9.6") && !new_enough("Python 2.7.18") && !new_enough(""));
    }
}
