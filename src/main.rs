#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use iced::widget::{button, column, container, progress_bar, row, text};
use iced::{
    Alignment, Background, Border, Color, Element, Fill, Length, Subscription, Task, Theme,
};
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
            size: iced::Size::new(800.0, 900.0),
            icon: Some(icon),
            ..iced::window::Settings::default()
        })
        .run()
}

fn theme(_app: &App) -> Theme {
    Theme::Dark
}

fn subscription(app: &App) -> Subscription<Message> {
    let progress = if app.busy {
        Subscription::run(progress_stream)
    } else {
        Subscription::none()
    };
    let file_events = iced::event::listen_with(file_event_message);
    Subscription::batch([progress, file_events])
}

fn file_event_message(
    event: iced::Event,
    _status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Window(iced::window::Event::FileDropped(path)) => {
            Some(Message::FileDropped(path))
        }
        iced::Event::Window(iced::window::Event::FileHovered(_)) => Some(Message::DragHover(true)),
        iced::Event::Window(iced::window::Event::FilesHoveredLeft) => {
            Some(Message::DragHover(false))
        }
        _ => None,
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
    fn setting(self) -> &'static str {
        match self {
            Self::Screen => "/screen",
            Self::Ebook => "/ebook",
            Self::Print => "/printer",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Screen => "Screen",
            Self::Ebook => "Ebook",
            Self::Print => "Print",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Screen => "Smallest file",
            Self::Ebook => "Balanced quality",
            Self::Print => "Sharper pages",
        }
    }
}

#[derive(Default)]
struct App {
    input: Option<PathBuf>,
    input_size: Option<u64>,
    preset: Preset,
    busy: bool,
    progress: f32,
    progress_direction: f32,
    drag_hovered: bool,
    status: String,
    result: Option<CompressionResult>,
}

#[derive(Debug, Clone)]
enum Message {
    ChooseFile,
    FileChosen(Option<PathBuf>),
    FileDropped(PathBuf),
    DragHover(bool),
    PresetChanged(Preset),
    Compress,
    CompressAnother,
    OpenOutputFolder,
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
            choose_pdf(app, path);
            Task::none()
        }
        Message::FileChosen(None) => Task::none(),
        Message::FileDropped(path) if !app.busy => {
            app.drag_hovered = false;
            choose_pdf(app, path);
            Task::none()
        }
        Message::FileDropped(_) => Task::none(),
        Message::DragHover(is_hovered) if !app.busy => {
            app.drag_hovered = is_hovered;
            Task::none()
        }
        Message::DragHover(_) => Task::none(),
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
            app.result = None;
            Task::perform(
                run_compression_off_thread(input, preset),
                Message::CompressionFinished,
            )
        }
        Message::Compress => Task::none(),
        Message::CompressAnother if !app.busy => {
            app.input = None;
            app.input_size = None;
            app.result = None;
            app.status.clear();
            Task::none()
        }
        Message::CompressAnother => Task::none(),
        Message::OpenOutputFolder if !app.busy => {
            if let Some(result) = &app.result {
                let folder = result.output.parent().unwrap_or_else(|| Path::new("."));
                if let Err(error) = open_output_folder(folder) {
                    app.status = error;
                }
            }
            Task::none()
        }
        Message::OpenOutputFolder => Task::none(),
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
            app.drag_hovered = false;
            match result {
                Ok(result) => {
                    app.status.clear();
                    app.result = Some(result);
                }
                Err(error) => {
                    app.result = None;
                    app.status = error;
                }
            }
            Task::none()
        }
    }
}

fn choose_pdf(app: &mut App, path: PathBuf) {
    if app.busy {
        return;
    }
    match validate_input(&path).and_then(|()| {
        fs::metadata(&path)
            .map(|metadata| metadata.len())
            .map_err(|error| format!("Could not read the PDF size: {error}"))
    }) {
        Ok(size) => {
            app.input = Some(path);
            app.input_size = Some(size);
            app.result = None;
            app.status.clear();
            app.drag_hovered = false;
        }
        Err(error) => app.status = error,
    }
}

fn view(app: &App) -> Element<'_, Message> {
    let header = row![
        container(text("PDF").size(18).color(Color::WHITE))
            .padding(12)
            .style(|_| container::Style {
                background: Some(Background::Color(accent_color())),
                border: Border::default().rounded(12),
                ..container::Style::default()
            }),
        column![
            text("PDF Compressor").size(27).color(text_color()),
            text("A smaller file, ready to share.")
                .size(14)
                .color(muted_color()),
        ]
        .spacing(3),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    let browse_button = button("Browse files")
        .on_press_maybe((!app.busy).then_some(Message::ChooseFile))
        .padding([10, 18])
        .style(secondary_button_style);
    let drop_title = if app.input.is_some() {
        "Drop another PDF to replace it"
    } else {
        "Drop your PDF here"
    };
    let drop_zone = container(
        column![
            text("↓").size(30).color(accent_color()),
            text(drop_title).size(19).color(text_color()),
            text("or browse from your computer · PDF files only")
                .size(13)
                .color(muted_color()),
            browse_button,
        ]
        .spacing(10)
        .align_x(Alignment::Center),
    )
    .padding([20, 18])
    .width(Length::Fill)
    .center_x(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(if app.drag_hovered {
            Color::from_rgb8(30, 52, 82)
        } else {
            panel_color()
        })),
        border: Border::default()
            .rounded(18)
            .width(if app.drag_hovered { 2.0 } else { 1.0 })
            .color(if app.drag_hovered {
                accent_color()
            } else {
                edge_color()
            }),
        ..container::Style::default()
    });

    let mut content = column![
        header,
        text("COMPRESS A PDF").size(12).color(muted_color()),
        drop_zone,
    ]
    .spacing(18)
    .width(Length::Fill);

    if let (Some(path), Some(size)) = (&app.input, app.input_size) {
        let filename = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Selected PDF".to_string());
        let folder = path
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        let file_card = container(
            column![
                row![
                    text("READY TO COMPRESS").size(11).color(accent_color()),
                    iced::widget::space::horizontal(),
                    text(format_bytes(size)).size(13).color(muted_color()),
                ]
                .align_y(Alignment::Center),
                text(filename).size(17).color(text_color()),
                text(folder).size(12).color(muted_color()),
            ]
            .spacing(8),
        )
        .padding(18)
        .width(Length::Fill)
        .style(panel_style);
        content = content.push(file_card);
    }

    let preset_cards = row![
        preset_card(app.preset, Preset::Screen, app.busy),
        preset_card(app.preset, Preset::Ebook, app.busy),
        preset_card(app.preset, Preset::Print, app.busy),
    ]
    .spacing(10)
    .width(Length::Fill);

    content = content
        .push(text("COMPRESSION PRESET").size(12).color(muted_color()))
        .push(preset_cards);

    let compress_button = button(if app.busy {
        "Compressing…"
    } else {
        "Compress PDF  →"
    })
    .on_press_maybe((!app.busy && app.input.is_some()).then_some(Message::Compress))
    .padding([14, 20])
    .width(Length::Fill)
    .style(primary_button_style);
    content = content.push(compress_button);

    if app.busy {
        content = content.push(
            container(
                column![
                    row![
                        text("Working on your PDF").size(13).color(text_color()),
                        iced::widget::space::horizontal(),
                        text("This can take a moment").size(12).color(muted_color()),
                    ]
                    .align_y(Alignment::Center),
                    progress_bar(0.0..=100.0, app.progress),
                ]
                .spacing(10),
            )
            .width(Length::Fill)
            .padding(16)
            .style(panel_style),
        );
    }

    if let Some(result) = &app.result {
        content = content.push(result_card(result));
    }
    if !app.status.is_empty() {
        content = content.push(
            container(
                text(&app.status)
                    .size(13)
                    .color(Color::from_rgb8(255, 193, 191)),
            )
            .padding(14)
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgb8(55, 31, 43))),
                border: Border::default()
                    .rounded(12)
                    .color(Color::from_rgb8(117, 61, 72)),
                ..container::Style::default()
            }),
        );
    }

    container(content)
        .padding(30)
        .width(Fill)
        .height(Fill)
        .center_x(Fill)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb8(12, 18, 31))),
            ..container::Style::default()
        })
        .into()
}

fn preset_card(selected: Preset, preset: Preset, disabled: bool) -> Element<'static, Message> {
    let is_selected = selected == preset;
    button(
        column![
            text(preset.title()).size(15).color(text_color()),
            text(preset.description()).size(12).color(muted_color()),
        ]
        .spacing(5)
        .align_x(Alignment::Start),
    )
    .on_press_maybe((!disabled).then_some(Message::PresetChanged(preset)))
    .padding(15)
    .width(Length::Fill)
    .style(move |_, status| {
        let background = if is_selected {
            Color::from_rgb8(30, 51, 79)
        } else if status == button::Status::Hovered {
            Color::from_rgb8(31, 42, 62)
        } else {
            panel_color()
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: text_color(),
            border: Border::default()
                .rounded(14)
                .width(if is_selected { 1.5 } else { 1.0 })
                .color(if is_selected {
                    accent_color()
                } else {
                    edge_color()
                }),
            ..button::Style::default()
        }
    })
    .into()
}

fn result_card(result: &CompressionResult) -> Element<'_, Message> {
    let (change, detail, saved) = size_change(result.input_size, result.output_size);
    let change_label = match saved {
        Some(true) => "SAVED",
        Some(false) => "SIZE CHANGE",
        None => "NO CHANGE",
    };
    let output_folder = result
        .output
        .parent()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let metrics = row![
        metric_card("ORIGINAL", format_bytes(result.input_size), None),
        metric_card("COMPRESSED", format_bytes(result.output_size), None),
        metric_card(change_label, change, saved,),
    ]
    .spacing(10)
    .width(Length::Fill);

    container(
        column![
            text("COMPRESSION COMPLETE").size(11).color(accent_color()),
            text(detail).size(23).color(text_color()),
            metrics,
            text(result.output.display().to_string())
                .size(13)
                .color(text_color()),
            text(output_folder).size(12).color(muted_color()),
            row![
                button("Open output folder")
                    .on_press(Message::OpenOutputFolder)
                    .padding([10, 15])
                    .style(secondary_button_style),
                button("Compress another")
                    .on_press(Message::CompressAnother)
                    .padding([10, 15])
                    .style(primary_button_style),
            ]
            .spacing(10),
        ]
        .spacing(13),
    )
    .padding(18)
    .width(Length::Fill)
    .style(|_| container::Style {
        background: Some(Background::Color(Color::from_rgb8(19, 39, 49))),
        border: Border::default()
            .rounded(16)
            .color(Color::from_rgb8(43, 91, 82)),
        ..container::Style::default()
    })
    .into()
}

fn metric_card(
    label: &'static str,
    value: String,
    saved: Option<bool>,
) -> Element<'static, Message> {
    let value_color = match saved {
        Some(true) => Color::from_rgb8(114, 224, 184),
        Some(false) => Color::from_rgb8(255, 194, 133),
        None => text_color(),
    };
    container(
        column![
            text(label).size(10).color(muted_color()),
            text(value).size(16).color(value_color),
        ]
        .spacing(6),
    )
    .padding(12)
    .width(Length::Fill)
    .style(panel_style)
    .into()
}

fn size_change(input_size: u64, output_size: u64) -> (String, String, Option<bool>) {
    if input_size == output_size {
        return (
            "No change".into(),
            "Your PDF is ready with the same file size".into(),
            None,
        );
    }
    let difference = input_size.abs_diff(output_size);
    let percentage = difference as f64 / input_size as f64 * 100.0;
    if output_size < input_size {
        (
            format!("{} smaller", format_bytes(difference)),
            format!("Saved {percentage:.1}% of the original size"),
            Some(true),
        )
    } else {
        (
            format!("{} larger", format_bytes(difference)),
            format!("Output is {percentage:.1}% larger"),
            Some(false),
        )
    }
}

fn panel_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel_color())),
        border: Border::default().rounded(14).color(edge_color()),
        ..container::Style::default()
    }
}

fn primary_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Disabled => Color::from_rgb8(57, 76, 102),
        button::Status::Hovered => Color::from_rgb8(91, 169, 255),
        button::Status::Pressed => Color::from_rgb8(48, 122, 206),
        button::Status::Active => accent_color(),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: Color::WHITE,
        border: Border::default().rounded(12),
        ..button::Style::default()
    }
}

fn secondary_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let background = if status == button::Status::Hovered {
        Color::from_rgb8(42, 57, 80)
    } else {
        Color::from_rgb8(34, 46, 66)
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: text_color(),
        border: Border::default().rounded(11).color(edge_color()),
        ..button::Style::default()
    }
}

fn panel_color() -> Color {
    Color::from_rgb8(21, 31, 49)
}

fn edge_color() -> Color {
    Color::from_rgb8(43, 58, 81)
}

fn accent_color() -> Color {
    Color::from_rgb8(66, 150, 242)
}

fn text_color() -> Color {
    Color::from_rgb8(238, 243, 250)
}

fn muted_color() -> Color {
    Color::from_rgb8(154, 170, 194)
}

fn open_output_folder(folder: &Path) -> Result<(), String> {
    let mut command = Command::new("explorer.exe");
    command.arg(folder);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open the output folder: {error}"))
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
    fn size_change_reports_savings_growth_and_no_change() {
        assert_eq!(
            size_change(1_000, 600),
            (
                "400 B smaller".into(),
                "Saved 40.0% of the original size".into(),
                Some(true),
            )
        );
        assert_eq!(
            size_change(1_000, 1_250),
            (
                "250 B larger".into(),
                "Output is 25.0% larger".into(),
                Some(false),
            )
        );
        assert_eq!(
            size_change(1_000, 1_000),
            (
                "No change".into(),
                "Your PDF is ready with the same file size".into(),
                None,
            )
        );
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
