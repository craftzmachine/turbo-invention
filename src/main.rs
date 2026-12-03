#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use iced::widget::{button, column, container, pick_list, progress_bar, row, text};
use iced::{Alignment, Element, Fill, Length, Subscription, Task, Theme};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn main() -> iced::Result {
    let icon = iced::window::icon::from_rgba(
        include_bytes!("../assets/pdf-compressor.rgba").to_vec(),
        256,
        256,
    )
    .expect("embedded app icon should be valid");

    iced::application(App::default, update, view)
        .title("PDF Compressor")
        .theme(theme)
        .subscription(subscription)
        .window(iced::window::Settings {
            size: iced::Size::new(620.0, 440.0),
            icon: Some(icon),
            ..iced::window::Settings::default()
        })
        .run()
}

fn theme(_app: &App) -> Theme {
    Theme::Dark
}

fn subscription(app: &App) -> Subscription<Message> {
    if app.busy {
        Subscription::run(progress_stream)
    } else {
        Subscription::none()
    }
}

fn progress_stream() -> impl iced::futures::Stream<Item = Message> {
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(35));
            if sender.unbounded_send(Message::ProgressTick).is_err() {
                break;
            }
        }
    });
    receiver
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Preset {
    Screen,
    #[default]
    Ebook,
    Print,
}

impl Preset {
    const ALL: [Self; 3] = [Self::Screen, Self::Ebook, Self::Print];

    fn setting(self) -> &'static str {
        match self {
            Self::Screen => "/screen",
            Self::Ebook => "/ebook",
            Self::Print => "/printer",
        }
    }
}

impl std::fmt::Display for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Screen => "Screen (smallest file)",
            Self::Ebook => "Ebook (balanced)",
            Self::Print => "Print (higher quality)",
        })
    }
}

#[derive(Default)]
struct App {
    input: Option<PathBuf>,
    preset: Preset,
    busy: bool,
    progress: f32,
    progress_direction: f32,
    status: String,
}

#[derive(Debug, Clone)]
enum Message {
    ChooseFile,
    FileChosen(Option<PathBuf>),
    PresetChanged(Preset),
    Compress,
    ProgressTick,
    CompressionFinished(Result<CompressionResult, String>),
}

#[derive(Debug, Clone)]
struct CompressionResult {
    output: PathBuf,
    input_size: u64,
    output_size: u64,
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::ChooseFile if !app.busy => Task::perform(
            async {
                rfd::AsyncFileDialog::new()
                    .add_filter("PDF document", &["pdf"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_path_buf())
            },
            Message::FileChosen,
        ),
        Message::ChooseFile => Task::none(),
        Message::FileChosen(Some(path)) => {
            app.input = Some(path);
            app.status.clear();
            Task::none()
        }
        Message::FileChosen(None) => Task::none(),
        Message::PresetChanged(preset) if !app.busy => {
            app.preset = preset;
            Task::none()
        }
        Message::PresetChanged(_) => Task::none(),
        Message::Compress if !app.busy => {
            let Some(input) = app.input.clone() else {
                app.status = "Choose a PDF file first.".into();
                return Task::none();
            };
            let preset = app.preset;
            app.busy = true;
            app.progress = 0.0;
            app.progress_direction = 1.0;
            app.status = "Compressing… this may take a moment.".into();
            Task::perform(
                run_compression_off_thread(input, preset),
                Message::CompressionFinished,
            )
        }
        Message::Compress => Task::none(),
        Message::ProgressTick if app.busy => {
            app.progress += app.progress_direction * 2.5;
            if app.progress >= 100.0 {
                app.progress = 100.0;
                app.progress_direction = -1.0;
            } else if app.progress <= 0.0 {
                app.progress = 0.0;
                app.progress_direction = 1.0;
            }
            Task::none()
        }
        Message::ProgressTick => Task::none(),
        Message::CompressionFinished(result) => {
            app.busy = false;
            app.progress = 0.0;
            app.status = match result {
                Ok(result) => {
                    let change = if result.output_size <= result.input_size {
                        format!(
                            "{} smaller",
                            format_bytes(result.input_size - result.output_size)
                        )
                    } else {
                        format!(
                            "{} larger",
                            format_bytes(result.output_size - result.input_size)
                        )
                    };
                    format!(
                        "Saved {}\n{} → {} ({change}).",
                        result.output.display(),
                        format_bytes(result.input_size),
                        format_bytes(result.output_size)
                    )
                }
                Err(error) => error,
            };
            Task::none()
        }
    }
}

fn view(app: &App) -> Element<'_, Message> {
    let chosen_file = app.input.as_ref().map_or_else(
        || text("No PDF selected").size(16),
        |path| text(path.display().to_string()).size(15),
    );

    let choose_button =
        button("Choose PDF…").on_press_maybe((!app.busy).then_some(Message::ChooseFile));
    let compress_button = button(if app.busy {
        "Compressing…"
    } else {
        "Compress PDF"
    })
    .on_press_maybe((!app.busy && app.input.is_some()).then_some(Message::Compress));

    let mut content = column![
        text("PDF Compressor").size(32),
        text("Create a smaller copy of a PDF with Ghostscript.").size(16),
        row![choose_button, chosen_file]
            .spacing(16)
            .align_y(Alignment::Center),
        text("Compression quality").size(16),
        pick_list(&Preset::ALL[..], Some(app.preset), Message::PresetChanged).width(Length::Fill),
        compress_button,
    ]
    .spacing(18)
    .align_x(Alignment::Start)
    .width(Length::Fill);

    if !app.status.is_empty() {
        content = content.push(text(&app.status).size(14));
    }
    if app.busy {
        content =
            content.push(container(progress_bar(0.0..=100.0, app.progress)).width(Length::Fill));
    }

    container(content)
        .padding(36)
        .width(Fill)
        .height(Fill)
        .center_x(Fill)
        .center_y(Fill)
        .into()
}

async fn run_compression_off_thread(
    input: PathBuf,
    preset: Preset,
) -> Result<CompressionResult, String> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(compress_pdf(&input, preset));
    });
    receiver
        .await
        .unwrap_or_else(|_| Err("Compression worker stopped unexpectedly.".into()))
}

fn compress_pdf(input: &Path, preset: Preset) -> Result<CompressionResult, String> {
    validate_input(input)?;
    let ghostscript = find_ghostscript().ok_or_else(|| {
        "Ghostscript was not found. Use the packaged app folder with its ghostscript runtime, install Ghostscript, or set GHOSTSCRIPT to its console executable.".to_string()
    })?;
    let input_size = fs::metadata(input)
        .map_err(|error| format!("Could not read the PDF: {error}"))?
        .len();
    let output = next_output_path(input)?;
    let temporary = temporary_output_path(&output)?;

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
            format!("Could not configure bundled Ghostscript resources: {error}")
        })?;
        command.env("GS_LIB", library_paths);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let result = command
        .output()
        .map_err(|error| format!("Could not start Ghostscript: {error}"));

    let process = match result {
        Ok(process) => process,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };

    if !process.status.success() {
        let _ = fs::remove_file(&temporary);
        let detail = String::from_utf8_lossy(&process.stderr).trim().to_string();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&process.stdout).trim().to_string()
        } else {
            detail
        };
        return Err(if detail.is_empty() {
            format!("Ghostscript failed with {}.", process.status)
        } else {
            format!("Ghostscript could not compress this PDF:\n{detail}")
        });
    }

    if let Err(error) = validate_pdf_output(&temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    // On Windows, rename fails if another file has appeared at the destination, so retry with a numbered name.
    let final_path = publish_without_overwrite(&temporary, &output)?;
    let output_size = fs::metadata(&final_path)
        .map_err(|error| {
            format!("Compression finished, but the output size could not be read: {error}")
        })?
        .len();

    Ok(CompressionResult {
        output: final_path,
        input_size,
        output_size,
    })
}

fn validate_input(path: &Path) -> Result<(), String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("The selected file cannot be opened: {error}"))?;
    if !metadata.is_file() {
        return Err("The selected path is not a file.".into());
    }
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    {
        return Err("Choose a file with a .pdf extension.".into());
    }
    if metadata.len() == 0 {
        return Err("The selected PDF is empty.".into());
    }
    let mut file =
        File::open(path).map_err(|error| format!("The selected file cannot be read: {error}"))?;
    let mut header_area = [0; 1024];
    let read = file
        .read(&mut header_area)
        .map_err(|error| format!("The selected file cannot be read: {error}"))?;
    if !header_area[..read]
        .windows(5)
        .any(|window| window == b"%PDF-")
    {
        return Err("The selected file does not contain a PDF header.".into());
    }
    Ok(())
}

fn validate_pdf_output(path: &Path) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|error| {
        format!("Ghostscript reported success but did not create an output PDF: {error}")
    })?;
    if metadata.len() == 0 {
        let _ = fs::remove_file(path);
        return Err("Ghostscript produced an empty output file.".into());
    }
    let mut file =
        File::open(path).map_err(|error| format!("Could not read compressed output: {error}"))?;
    let mut header = [0; 5];
    let read = file
        .read(&mut header)
        .map_err(|error| format!("Could not verify compressed output: {error}"))?;
    if read < 5 || &header != b"%PDF-" {
        let _ = fs::remove_file(path);
        return Err("Ghostscript output did not have a valid PDF header.".into());
    }
    Ok(())
}

fn next_output_path(input: &Path) -> Result<PathBuf, String> {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .ok_or_else(|| "The selected file has no valid name.".to_string())?;
    let mut name = stem.to_os_string();
    name.push("_compressed.pdf");
    let candidate = parent.join(name);
    if !candidate.exists() {
        return Ok(candidate);
    }
    for index in 2..=u32::MAX {
        let mut name = stem.to_os_string();
        name.push(format!("_compressed_{index}.pdf"));
        let candidate = parent.join(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("Could not find an available output filename.".into())
}

fn temporary_output_path(output: &Path) -> Result<PathBuf, String> {
    for _ in 0..100 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut name = output.file_stem().unwrap_or_default().to_os_string();
        name.push(format!(".tmp-{}-{sequence}.pdf", std::process::id()));
        let candidate = output.with_file_name(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Could not prepare a temporary output file: {error}"
                ));
            }
        }
    }
    Err("Could not reserve a temporary output filename.".into())
}

fn publish_without_overwrite(temporary: &Path, initial: &Path) -> Result<PathBuf, String> {
    let parent = initial.parent().unwrap_or_else(|| Path::new("."));
    let stem = initial.file_stem().unwrap_or_default().to_string_lossy();
    let mut candidate = initial.to_path_buf();
    for index in 1..=u32::MAX {
        match fs::rename(temporary, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                candidate = if index == 1 {
                    parent.join(format!("{stem}_2.pdf"))
                } else {
                    parent.join(format!("{stem}_{}.pdf", index + 1))
                };
            }
            Err(error) => {
                let _ = fs::remove_file(temporary);
                return Err(format!("Could not save the compressed PDF: {error}"));
            }
        }
    }
    let _ = fs::remove_file(temporary);
    Err("Could not find an available output filename.".into())
}

struct GhostscriptRuntime {
    executable: PathBuf,
    library_paths: Option<Vec<PathBuf>>,
}

fn find_ghostscript() -> Option<GhostscriptRuntime> {
    if let Some(executable) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .and_then(|directory| find_bundled_ghostscript(&directory))
    {
        return Some(executable);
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
            let executable = version.join("bin").join("gswin64c.exe");
            if executable.is_file() {
                return Some(GhostscriptRuntime {
                    executable,
                    library_paths: None,
                });
            }
            let executable = version.join("bin").join("gswin32c.exe");
            if executable.is_file() {
                return Some(GhostscriptRuntime {
                    executable,
                    library_paths: None,
                });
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

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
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
        let directory = std::env::temp_dir().join(format!("pdf-compressor-test-{id}"));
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
    fn input_validation_requires_existing_nonempty_pdf() {
        let directory = temp_dir();
        let missing = directory.join("missing.pdf");
        assert!(
            validate_input(&missing)
                .unwrap_err()
                .contains("cannot be opened")
        );
        let non_pdf = directory.join("notes.txt");
        fs::write(&non_pdf, b"not pdf").unwrap();
        assert!(validate_input(&non_pdf).unwrap_err().contains(".pdf"));
        let invalid_pdf = directory.join("invalid.pdf");
        fs::write(&invalid_pdf, b"not actually a PDF").unwrap();
        assert!(
            validate_input(&invalid_pdf)
                .unwrap_err()
                .contains("PDF header")
        );
        let empty = directory.join("empty.pdf");
        fs::write(&empty, b"").unwrap();
        assert!(validate_input(&empty).unwrap_err().contains("empty"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn output_naming_avoids_existing_files() {
        let directory = temp_dir();
        let input = directory.join("paper.pdf");
        fs::write(&input, b"pdf").unwrap();
        assert_eq!(
            next_output_path(&input).unwrap(),
            directory.join("paper_compressed.pdf")
        );
        fs::write(directory.join("paper_compressed.pdf"), b"existing").unwrap();
        assert_eq!(
            next_output_path(&input).unwrap(),
            directory.join("paper_compressed_2.pdf")
        );
        let _ = fs::remove_dir_all(directory);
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

    #[test]
    fn publishes_to_a_new_name_if_destination_appears() {
        let directory = temp_dir();
        let temporary = directory.join("tmp.pdf");
        let output = directory.join("paper_compressed.pdf");
        fs::write(&temporary, b"%PDF-new").unwrap();
        fs::write(&output, b"original").unwrap();
        let published = publish_without_overwrite(&temporary, &output).unwrap();
        assert_eq!(published, directory.join("paper_compressed_2.pdf"));
        assert_eq!(fs::read(&output).unwrap(), b"original");
        assert_eq!(fs::read(&published).unwrap(), b"%PDF-new");
        let _ = fs::remove_dir_all(directory);
    }
}
