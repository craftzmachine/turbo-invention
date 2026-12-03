use crate::files;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Preset {
    Screen,
    #[default]
    Ebook,
    Print,
}

impl Preset {
    pub(crate) fn setting(self) -> &'static str {
        match self {
            Self::Screen => "/screen",
            Self::Ebook => "/ebook",
            Self::Print => "/printer",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Screen => "Screen",
            Self::Ebook => "Ebook",
            Self::Print => "Print",
        }
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Screen => "Smallest file",
            Self::Ebook => "Balanced quality",
            Self::Print => "Sharper pages",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CompressionResult {
    pub(crate) output: PathBuf,
    pub(crate) input_size: u64,
    pub(crate) output_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CompressionError {
    Cancelled,
    Failed(String),
}

impl CompressionError {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Cancelled => "Compression cancelled. Temporary output was removed.".into(),
            Self::Failed(message) => message.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub(crate) fn compress_pdf(
    input: &Path,
    output_directory: &Path,
    preset: Preset,
    cancellation: &CancellationToken,
) -> Result<CompressionResult, CompressionError> {
    files::validate_input(input).map_err(CompressionError::Failed)?;
    if cancellation.is_cancelled() {
        return Err(CompressionError::Cancelled);
    }

    let ghostscript = find_ghostscript().ok_or_else(|| {
        CompressionError::Failed(
            "Ghostscript was not found. Use the packaged app folder with its ghostscript runtime, install Ghostscript, or set GHOSTSCRIPT to its console executable.".into(),
        )
    })?;
    let input_size = fs::metadata(input)
        .map_err(|error| CompressionError::Failed(format!("Could not read the PDF: {error}")))?
        .len();
    let output =
        files::next_output_path(input, output_directory).map_err(CompressionError::Failed)?;
    let temporary = files::temporary_output_path(&output).map_err(CompressionError::Failed)?;

    let mut command = Command::new(&ghostscript.executable);
    command
        .arg("-dSAFER")
        .arg("-sDEVICE=pdfwrite")
        .arg("-dCompatibilityLevel=1.7")
        .arg(format!("-dPDFSETTINGS={}", preset.setting()))
        .arg("-dNOPAUSE")
        .arg("-dBATCH")
        .arg(format!("-sOutputFile={}", temporary.display()))
        .arg(input);
    if let Some(library_paths) = ghostscript.library_paths {
        let library_paths = std::env::join_paths(library_paths).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            CompressionError::Failed(format!(
                "Could not configure bundled Ghostscript resources: {error}"
            ))
        })?;
        command.env("GS_LIB", library_paths);
    }
    suppress_console(&mut command);

    let process = match run_to_temporary_output(command, cancellation, &temporary) {
        Ok(process) => process,
        Err(error) => return Err(error),
    };

    if cancellation.is_cancelled() {
        let _ = fs::remove_file(&temporary);
        return Err(CompressionError::Cancelled);
    }
    if !process.status.success() {
        let _ = fs::remove_file(&temporary);
        let detail = String::from_utf8_lossy(&process.stderr).trim().to_string();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&process.stdout).trim().to_string()
        } else {
            detail
        };
        return Err(CompressionError::Failed(if detail.is_empty() {
            format!("Ghostscript failed with {}.", process.status)
        } else {
            format!("Ghostscript could not compress this PDF:\n{detail}")
        }));
    }

    if let Err(error) = files::validate_pdf_output(&temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(CompressionError::Failed(error));
    }
    if cancellation.is_cancelled() {
        let _ = fs::remove_file(&temporary);
        return Err(CompressionError::Cancelled);
    }

    let final_path =
        files::publish_without_overwrite(&temporary, &output).map_err(CompressionError::Failed)?;
    let output_size = fs::metadata(&final_path)
        .map_err(|error| {
            CompressionError::Failed(format!(
                "Compression finished, but the output size could not be read: {error}"
            ))
        })?
        .len();

    Ok(CompressionResult {
        output: final_path,
        input_size,
        output_size,
    })
}

fn run_to_temporary_output(
    command: Command,
    cancellation: &CancellationToken,
    temporary_output: &Path,
) -> Result<ProcessOutput, CompressionError> {
    match run_process(command, cancellation) {
        Ok(output) => Ok(output),
        Err(error) => {
            let _ = fs::remove_file(temporary_output);
            Err(error)
        }
    }
}

#[derive(Debug)]
struct ProcessOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_process(
    mut command: Command,
    cancellation: &CancellationToken,
) -> Result<ProcessOutput, CompressionError> {
    if cancellation.is_cancelled() {
        return Err(CompressionError::Cancelled);
    }

    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            CompressionError::Failed(format!("Could not start Ghostscript: {error}"))
        })?;
    let stdout_reader = read_pipe(child.stdout.take());
    let stderr_reader = read_pipe(child.stderr.take());

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if cancellation.is_cancelled() => {
                stop_child(&mut child);
                join_reader(stdout_reader);
                join_reader(stderr_reader);
                return Err(CompressionError::Cancelled);
            }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(error) => {
                stop_child(&mut child);
                join_reader(stdout_reader);
                join_reader(stderr_reader);
                return Err(CompressionError::Failed(format!(
                    "Could not monitor Ghostscript: {error}"
                )));
            }
        }
    };

    Ok(ProcessOutput {
        status,
        stdout: join_reader(stdout_reader),
        stderr: join_reader(stderr_reader),
    })
}

fn read_pipe(pipe: Option<impl Read + Send + 'static>) -> Option<thread::JoinHandle<Vec<u8>>> {
    pipe.map(|mut pipe| {
        thread::spawn(move || {
            let mut output = Vec::new();
            let _ = pipe.read_to_end(&mut output);
            output
        })
    })
}

fn join_reader(reader: Option<thread::JoinHandle<Vec<u8>>>) -> Vec<u8> {
    reader
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default()
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn suppress_console(command: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}

struct GhostscriptRuntime {
    executable: PathBuf,
    library_paths: Option<Vec<PathBuf>>,
}

fn find_ghostscript() -> Option<GhostscriptRuntime> {
    if let Some(runtime) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .and_then(|directory| find_bundled_ghostscript(&directory))
    {
        return Some(runtime);
    }
    if let Some(configured) = std::env::var_os("GHOSTSCRIPT") {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Some(GhostscriptRuntime {
                executable: path,
                library_paths: None,
            });
        }
    }
    for executable in ["gswin64c.exe", "gswin32c.exe"] {
        if let Some(path) = find_on_path(executable) {
            return Some(GhostscriptRuntime {
                executable: path,
                library_paths: None,
            });
        }
    }
    for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
        let Some(root) = std::env::var_os(variable) else {
            continue;
        };
        let gs_root = PathBuf::from(root).join("gs");
        let Ok(entries) = fs::read_dir(gs_root) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        versions.sort_by(|left, right| right.file_name().cmp(&left.file_name()));
        for version in versions {
            for executable in ["gswin64c.exe", "gswin32c.exe"] {
                let executable = version.join("bin").join(executable);
                if executable.is_file() {
                    return Some(GhostscriptRuntime {
                        executable,
                        library_paths: None,
                    });
                }
            }
        }
    }
    None
}

fn find_bundled_ghostscript(app_directory: &Path) -> Option<GhostscriptRuntime> {
    let root = app_directory.join("ghostscript");
    for name in ["gswin64c.exe", "gswin32c.exe"] {
        let executable = root.join("bin").join(name);
        if executable.is_file() {
            return Some(GhostscriptRuntime {
                executable,
                library_paths: Some(vec![
                    root.join("lib"),
                    root.join("Resource").join("Init"),
                    root.join("Resource"),
                    root.join("fonts"),
                ]),
            });
        }
    }
    None
}

fn find_on_path(executable: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(executable))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("pdf-compressor-engine-test-{id}"));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn presets_map_to_ghostscript_settings() {
        assert_eq!(Preset::Screen.setting(), "/screen");
        assert_eq!(Preset::Ebook.setting(), "/ebook");
        assert_eq!(Preset::Print.setting(), "/printer");
        assert_eq!(Preset::default(), Preset::Ebook);
    }

    #[test]
    fn bundled_ghostscript_is_found_next_to_the_app() {
        let directory = temp_dir();
        let ghostscript = directory
            .join("ghostscript")
            .join("bin")
            .join("gswin64c.exe");
        fs::create_dir_all(ghostscript.parent().unwrap()).unwrap();
        fs::write(&ghostscript, b"test executable").unwrap();

        let runtime = find_bundled_ghostscript(&directory).unwrap();
        assert_eq!(runtime.executable, ghostscript);
        assert!(runtime.library_paths.is_some());
        let _ = fs::remove_dir_all(directory);
    }

    #[cfg(windows)]
    #[test]
    fn cancelling_a_process_stops_it_and_removes_temporary_output() {
        let directory = temp_dir();
        let temporary = directory.join("partial.pdf");
        fs::write(&temporary, b"partial data").unwrap();

        let mut command = Command::new("powershell.exe");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 30",
        ]);
        suppress_console(&mut command);
        let token = CancellationToken::default();
        let worker_token = token.clone();
        let worker_output = temporary.clone();
        let worker =
            thread::spawn(move || run_to_temporary_output(command, &worker_token, &worker_output));

        thread::sleep(Duration::from_millis(200));
        token.cancel();
        assert_eq!(
            worker.join().unwrap().unwrap_err(),
            CompressionError::Cancelled
        );
        assert!(!temporary.exists());
        let _ = fs::remove_dir_all(directory);
    }
}
