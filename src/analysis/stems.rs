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
            Accel::Cpu => "CPU only",
        }
    }

    fn index_url(self) -> Option<&'static str> {
        // on a Mac, PyPI's PyTorch is the one to use: it runs on Apple Silicon's
        // GPU (Metal), which the engine picks automatically
        if cfg!(target_os = "macos") {
            return None;
        }
        match self {
            Accel::Nvidia => None, // PyPI's torch wheels ship with CUDA on Linux and Windows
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

pub fn data_dir() -> PathBuf {
    dirs::data_dir()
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

fn system_python() -> Option<String> {
    let candidates: &[&str] = if cfg!(windows) {
        &["py", "python"]
    } else {
        &["python3.12", "python3.11", "python3.13", "python3"]
    };
    for c in candidates {
        if let Ok(o) = Command::new(c).arg("--version").output() {
            if o.status.success() {
                return Some(c.to_string());
            }
        }
    }
    None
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
    match Command::new(venv_python())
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
    let py =
        system_python().ok_or(if cfg!(target_os = "macos") {
            "Python 3 isn't installed. Get it from python.org, or with Homebrew: brew install python"
        } else {
            "Python 3 isn't installed. On Fedora: sudo dnf install python3"
        })?;
    std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
    if !venv_python().exists() {
        log("Creating the Python environment…");
        let mut c = Command::new(&py);
        if cfg!(windows) && py == "py" {
            c.arg("-3");
        }
        run_logged(c.arg("-m").arg("venv").arg(venv_dir()), log)?;
    }
    let pip = |args: &[&str], log: &mut dyn FnMut(&str)| -> Result<(), String> {
        let mut c = Command::new(venv_python());
        c.args(["-m", "pip", "install", "--progress-bar", "off", "--upgrade"])
            .args(args);
        run_logged(&mut c, log)
    };
    log("Updating pip…");
    pip(&["pip", "wheel"], log)?;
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
    let mut c = Command::new(venv_python());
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
