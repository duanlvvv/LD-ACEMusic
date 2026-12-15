//! Install SheetSage2 and FFmpeg for covers, without the user's help.
//!
//! Everything goes into one folder beside the managed runtime, laid out as the manual guide
//! (docs/COVER.md) lays it out: `SheetSage2/`, `MERT-v2-FullSong/`, `.venv/`, and `ffmpeg/`.
//! Nothing outside it changes: no PATH entry, no administrator rights, no account. Every
//! download is pinned to the version that was tested. An interrupted setup continues where
//! it stopped.
use crate::{fetch, runtime};
use anyhow::{Context, Result, bail};
use fs2::FileExt;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

/// The setting that asks the service to install: saved by the setup page and the page's
/// button, removed once the installation works, so an interrupted one continues next time.
pub const WANTED: &str = "cover_setup";

/// SheetSage2 names FFmpeg 6.1 with shared libraries.
const FFMPEG_URL: &str = "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2025-08-31-13-00/ffmpeg-n6.1.3-win64-gpl-shared-6.1.zip";
const FFMPEG_SHA256: &str = "bfd85c9977d61f05ab00349d0d172555870f9d0772138806ed9e00e4179b8e21";

const PYTHON: &str = "3.11";
/// CUDA 12.8 is the first with kernels for the RTX 50 series; it also serves older cards.
const TORCH_INDEX: &str = "https://download.pytorch.org/whl/cu128";
const TORCH: [&str; 2] = ["torch==2.8.0+cu128", "torchaudio==2.8.0+cu128"];
const REQUIREMENTS: &str = include_str!("../assets/sheetsage2-requirements.txt");

/// Folder, repository and commit. The repositories hold Python code that SheetSage2 runs,
/// so a later change there must not reach users untested.
const MODELS: [(&str, &str, &str); 2] = [
    (
        "SheetSage2",
        "m-a-p/SheetSage2",
        "fc5537d158e6045d5f45b3410c831fce638ca4c1",
    ),
    (
        "MERT-v2-FullSong",
        "m-a-p/MERT-v2-FullSong",
        "ef3b0e441d17b9f6ecd3b031d8d6d2d8f25fc683",
    ),
];

const GIB: u64 = 1 << 30;

/// Where the automatic setup installs.
pub fn root() -> PathBuf {
    runtime::root().with_file_name("sheetsage2")
}

/// The folder of the FFmpeg programs this setup installs; it may not exist.
pub fn tools() -> PathBuf {
    root().join("ffmpeg").join("bin")
}

fn python(root: &Path) -> PathBuf {
    root.join(".venv").join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    })
}

/// Whether a folder has the parts a cover needs. The service's own check runs them.
pub fn complete(root: &Path) -> bool {
    python(root).is_file()
        && MODELS
            .iter()
            .all(|(folder, ..)| root.join(folder).join("model.safetensors").is_file())
}

/// Whether the saved settings name a folder that works.
pub fn installed() -> bool {
    crate::settings::read()["sheetsage2"]
        .as_str()
        .is_some_and(|folder| complete(Path::new(folder)))
}

/// The pinned packages are the Windows x64 and NVIDIA ones.
pub fn supported(hardware: &crate::hardware::Hardware) -> bool {
    cfg!(all(windows, target_arch = "x86_64"))
        && hardware.gpu().is_some_and(|gpu| gpu.vendor == "nvidia")
}

/// Download a file once and check it. The final name only ever holds a verified file.
fn download(url: &str, sha256: &str, target: &Path, progress: &mut impl FnMut(&str)) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(1800)))
        .proxy(fetch::proxy())
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .with_context(|| format!("Could not download {url}"))?;
    let part = target.with_extension("part");
    let mut output = fs::File::create(&part)?;
    let mut reader = response.body_mut().as_reader();
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let (mut done, mut shown) = (0u64, 0u64);
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        output.write_all(&buffer[..read])?;
        done += read as u64;
        if done - shown >= 4 << 20 {
            shown = done;
            progress(&format!("[ffmpeg] {} MiB", done >> 20));
        }
    }
    drop(output);
    let actual: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != sha256 {
        fs::remove_file(&part)?;
        bail!("The downloaded file does not match its checksum: {url}");
    }
    fs::rename(part, target)?;
    Ok(())
}

fn install_ffmpeg(root: &Path, progress: &mut impl FnMut(&str)) -> Result<()> {
    if ["ffmpeg.exe", "ffprobe.exe"]
        .iter()
        .all(|name| root.join("ffmpeg/bin").join(name).is_file())
    {
        return Ok(());
    }
    progress("[ffmpeg]");
    let archive = root.join("ffmpeg.zip");
    download(FFMPEG_URL, FFMPEG_SHA256, &archive, progress)?;
    let unpacked = root.join("ffmpeg.new");
    if unpacked.exists() {
        fs::remove_dir_all(&unpacked)?;
    }
    fs::create_dir_all(&unpacked)?;
    // Windows' own tar reads zip files. Named by its path: Git's tar, which does not, may
    // come first on PATH.
    let tar = PathBuf::from(env::var_os("SystemRoot").context("SystemRoot is not set")?)
        .join("System32/tar.exe");
    let mut command = Command::new(tar);
    command
        .arg("-xf")
        .arg(&archive)
        .args(["--strip-components", "1", "-C"])
        .arg(&unpacked);
    runtime::run(&mut command, progress).context("Could not unpack FFmpeg")?;
    let target = root.join("ffmpeg");
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(unpacked, target)?;
    fs::remove_file(archive)?;
    Ok(())
}

fn install_packages(root: &Path, progress: &mut impl FnMut(&str)) -> Result<()> {
    // Written last, with what was installed: a changed list installs again.
    let marker = root.join("packages");
    let wanted = format!("{PYTHON}\n{}\n{REQUIREMENTS}", TORCH.join("\n"));
    if python(root).is_file() && fs::read_to_string(&marker).is_ok_and(|text| text == wanted) {
        return Ok(());
    }
    progress("[packages]");
    let mut progress = |line: &str| progress(&format!("[packages] {}", line.trim()));
    let runtime_root = runtime::root();
    fs::create_dir_all(&runtime_root)?;
    let uv = runtime::find_uv(&runtime_root, &mut progress)?;
    if !python(root).is_file() {
        let mut venv = Command::new(&uv);
        runtime::isolate(&mut venv);
        runtime::managed_python(&mut venv);
        venv.args(["venv", "--clear", "--python", PYTHON, "--managed-python"])
            .arg(root.join(".venv"))
            .env("UV_PYTHON_INSTALL_DIR", runtime_root.join("python"))
            .env("UV_PYTHON_DOWNLOADS", "automatic");
        runtime::run(&mut venv, &mut progress)?;
    }
    let requirements = root.join("requirements.txt");
    fs::write(&requirements, REQUIREMENTS)?;
    let install = || {
        let mut command = Command::new(&uv);
        runtime::isolate(&mut command);
        command
            .args(["pip", "install", "--python"])
            .arg(python(root))
            // PyTorch's wheel is 3.5 GB: a slow connection must not count as a dead one.
            .env("UV_HTTP_TIMEOUT", "300");
        command
    };
    // The rest comes first so that PyTorch's own index supplies PyTorch and nothing else.
    let mut rest = install();
    rest.arg("-r").arg(&requirements);
    runtime::run(&mut rest, &mut progress)?;
    let mut torch = install();
    torch.args(TORCH).args(["--index-url", TORCH_INDEX]);
    runtime::run(&mut torch, &mut progress)?;
    fs::write(marker, wanted)?;
    Ok(())
}

fn install_models(root: &Path, progress: &mut impl FnMut(&str)) -> Result<()> {
    progress("[models]");
    for (folder, repository, revision) in MODELS {
        let hub = fetch::Hub::pinned(repository, revision);
        let target = root.join(folder);
        let marker = root.join(format!("{folder}.revision"));
        if target.join("model.safetensors").is_file()
            && fs::read_to_string(&marker).is_ok_and(|text| text == revision)
        {
            continue;
        }
        let files = hub.list()?;
        let mut shown = String::new();
        fetch::download(&hub, &files, &target, &AtomicBool::new(false), &mut |now| {
            let line = format!(
                "[models] {folder}: {:.2} / {:.2} GiB",
                now.bytes_done as f64 / GIB as f64,
                now.bytes as f64 / GIB as f64
            );
            if line != shown {
                progress(&line);
                shown = line;
            }
        })?;
        fs::write(marker, revision)?;
    }
    Ok(())
}

/// Import what a transcription imports, and reach the graphics card.
fn check(root: &Path, progress: &mut impl FnMut(&str)) -> Result<()> {
    progress("[check]");
    let mut command = Command::new(python(root));
    runtime::isolate(&mut command);
    runtime::quiet_console(&mut command);
    let output = command
        .args([
            "-I",
            "-c",
            "import torch, torchaudio, transformers, scipy, pretty_midi, mir_eval\n\
             assert torch.cuda.is_available(), 'PyTorch does not see the graphics card'",
        ])
        .output()?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        bail!(
            "SheetSage2 was installed but does not start: {}",
            text.trim().lines().last().unwrap_or("no output")
        );
    }
    Ok(())
}

/// Install everything that is missing, then save the folder for the service. Each progress
/// line starts with its step: `[ffmpeg]`, `[packages]`, `[models]` or `[check]`.
pub fn install(mut progress: impl FnMut(&str)) -> Result<PathBuf> {
    if !supported(&crate::hardware::detect()) {
        bail!(
            "Automatic SheetSage2 setup supports Windows x64 with an NVIDIA GPU. On another \
             computer install it as docs/COVER.md shows."
        );
    }
    let root = root();
    fs::create_dir_all(&root)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("setup.lock"))?;
    lock.try_lock_exclusive()
        .context("Another SheetSage2 setup is running")?;
    // 7.3 GB of packages and 2.6 GB of models; what an earlier attempt brought counts.
    let needed = if complete(&root) {
        0
    } else if root.join("packages").is_file() {
        3 * GIB
    } else {
        12 * GIB
    };
    let free = fs2::available_space(&root)?;
    if free < needed {
        bail!(
            "SheetSage2 needs {} GB of free disk space, and {} has {} GB",
            needed / GIB,
            root.display(),
            free / GIB
        );
    }
    // FFmpeg first: MP4 uploads work as soon as it is there.
    install_ffmpeg(&root, &mut progress)?;
    install_packages(&root, &mut progress)?;
    install_models(&root, &mut progress)?;
    check(&root, &mut progress)?;
    crate::settings::merge(&json!({"sheetsage2": root, WANTED: null}))?;
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_package_is_pinned_and_pytorch_is_left_to_its_own_index() {
        for line in REQUIREMENTS.lines().filter(|line| !line.starts_with('#')) {
            let (name, version) = line.split_once("==").expect(line);
            assert!(!name.starts_with("torch"), "{line}");
            assert!(version.starts_with(|c: char| c.is_ascii_digit()), "{line}");
        }
    }

    #[test]
    fn models_are_pinned_to_commits() {
        for (_, _, revision) in MODELS {
            assert!(revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn a_folder_is_complete_only_with_both_models_and_python() {
        let root = env::temp_dir().join(format!("acemusic-sheetsage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (folder, ..) in MODELS {
            assert!(!complete(&root));
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("model.safetensors"), "").unwrap();
        }
        assert!(!complete(&root));
        fs::create_dir_all(python(&root).parent().unwrap()).unwrap();
        fs::write(python(&root), "").unwrap();
        assert!(complete(&root));
        fs::remove_dir_all(root).unwrap();
    }
}
