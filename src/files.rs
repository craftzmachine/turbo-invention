use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SizeChange {
    pub(crate) amount: String,
    pub(crate) detail: String,
    pub(crate) saved: Option<bool>,
}

pub(crate) fn validate_input(path: &Path) -> Result<(), String> {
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

pub(crate) fn validate_pdf_output(path: &Path) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|error| {
        format!("Ghostscript reported success but did not create an output PDF: {error}")
    })?;
    if metadata.len() == 0 {
        return Err("Ghostscript produced an empty output file.".into());
    }
    let mut file =
        File::open(path).map_err(|error| format!("Could not read compressed output: {error}"))?;
    let mut header = [0; 5];
    let read = file
        .read(&mut header)
        .map_err(|error| format!("Could not verify compressed output: {error}"))?;
    if read < 5 || &header != b"%PDF-" {
        return Err("Ghostscript output did not have a valid PDF header.".into());
    }
    Ok(())
}

pub(crate) fn next_output_path(input: &Path, output_directory: &Path) -> Result<PathBuf, String> {
    next_output_path_with_suffix(input, output_directory, "_compressed.pdf")
}

pub(crate) fn next_excel_output_path(
    input: &Path,
    output_directory: &Path,
) -> Result<PathBuf, String> {
    next_output_path_with_suffix(input, output_directory, "_converted.xlsx")
}

fn next_output_path_with_suffix(
    input: &Path,
    output_directory: &Path,
    suffix: &str,
) -> Result<PathBuf, String> {
    let stem = input
        .file_stem()
        .ok_or_else(|| "The selected file has no valid name.".to_string())?;
    let mut name = stem.to_os_string();
    name.push(suffix);
    let candidate = output_directory.join(name);
    if !candidate.exists() {
        return Ok(candidate);
    }
    for index in 2..=u32::MAX {
        let mut name = stem.to_os_string();
        let (suffix_stem, extension) = suffix
            .rsplit_once('.')
            .ok_or_else(|| "The output extension is invalid.".to_string())?;
        name.push(format!("{suffix_stem}_{index}.{extension}"));
        let candidate = output_directory.join(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("Could not find an available output filename.".into())
}

pub(crate) fn temporary_output_path(output: &Path) -> Result<PathBuf, String> {
    for _ in 0..100 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut name = output.file_stem().unwrap_or_default().to_os_string();
        let extension = output
            .extension()
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .unwrap_or_default();
        name.push(format!(".tmp-{}-{sequence}{extension}", std::process::id()));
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

pub(crate) fn publish_without_overwrite(
    temporary: &Path,
    initial: &Path,
) -> Result<PathBuf, String> {
    let parent = initial.parent().unwrap_or_else(|| Path::new("."));
    let stem = initial.file_stem().unwrap_or_default().to_string_lossy();
    let extension = initial
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    let mut candidate = initial.to_path_buf();
    for index in 1..=u32::MAX {
        // A hard link creates the destination atomically and fails if it exists. On
        // Windows, rename may replace an existing file, which is unsafe here.
        match fs::hard_link(temporary, &candidate) {
            Ok(()) => {
                fs::remove_file(temporary).map_err(|error| {
                    format!(
                        "Saved the output file but could not remove its temporary file: {error}"
                    )
                })?;
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                candidate = if index == 1 {
                    parent.join(format!("{stem}_2{extension}"))
                } else {
                    parent.join(format!("{stem}_{}{extension}", index + 1))
                };
            }
            Err(error) => {
                let _ = fs::remove_file(temporary);
                return Err(format!("Could not save the output file: {error}"));
            }
        }
    }
    let _ = fs::remove_file(temporary);
    Err("Could not find an available output filename.".into())
}

pub(crate) fn size_change(input_size: u64, output_size: u64) -> SizeChange {
    if input_size == output_size {
        return SizeChange {
            amount: "No change".into(),
            detail: "Your PDF is ready with the same file size".into(),
            saved: None,
        };
    }
    let difference = input_size.abs_diff(output_size);
    let percentage = if input_size == 0 {
        0.0
    } else {
        difference as f64 / input_size as f64 * 100.0
    };
    if output_size < input_size {
        SizeChange {
            amount: format!("{} smaller", format_bytes(difference)),
            detail: format!("Saved {percentage:.1}% of the original size"),
            saved: Some(true),
        }
    } else {
        SizeChange {
            amount: format!("{} larger", format_bytes(difference)),
            detail: format!("Output is {percentage:.1}% larger"),
            saved: Some(false),
        }
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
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

pub(crate) fn open_file(path: &Path) -> Result<(), String> {
    open_with_explorer(path)
}

pub(crate) fn open_folder(path: &Path) -> Result<(), String> {
    open_with_explorer(path)
}

fn open_with_explorer(path: &Path) -> Result<(), String> {
    let mut command = Command::new("explorer.exe");
    command.arg(path);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open the selected path: {error}"))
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
        let directory = std::env::temp_dir().join(format!("pdf-compressor-files-test-{id}"));
        fs::create_dir_all(&directory).unwrap();
        directory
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
    fn output_naming_uses_selected_folder_and_avoids_existing_files() {
        let root = temp_dir();
        let source_folder = root.join("source");
        let output_folder = root.join("output");
        fs::create_dir_all(&source_folder).unwrap();
        fs::create_dir_all(&output_folder).unwrap();
        let input = source_folder.join("paper.pdf");

        assert_eq!(
            next_output_path(&input, &output_folder).unwrap(),
            output_folder.join("paper_compressed.pdf")
        );
        fs::write(output_folder.join("paper_compressed.pdf"), b"existing").unwrap();
        assert_eq!(
            next_output_path(&input, &output_folder).unwrap(),
            output_folder.join("paper_compressed_2.pdf")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn excel_output_naming_uses_numbered_non_conflicting_names() {
        let directory = temp_dir();
        let input = directory.join("report.pdf");
        assert_eq!(
            next_excel_output_path(&input, &directory).unwrap(),
            directory.join("report_converted.xlsx")
        );
        fs::write(directory.join("report_converted.xlsx"), b"existing").unwrap();
        assert_eq!(
            next_excel_output_path(&input, &directory).unwrap(),
            directory.join("report_converted_2.xlsx")
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn size_change_handles_smaller_equal_and_larger_outputs() {
        assert_eq!(
            size_change(1_000, 600),
            SizeChange {
                amount: "400 B smaller".into(),
                detail: "Saved 40.0% of the original size".into(),
                saved: Some(true),
            }
        );
        assert_eq!(size_change(1_000, 1_000).saved, None);
        assert_eq!(
            size_change(1_000, 1_250),
            SizeChange {
                amount: "250 B larger".into(),
                detail: "Output is 25.0% larger".into(),
                saved: Some(false),
            }
        );
    }

    #[test]
    fn publish_collision_keeps_existing_destination_intact() {
        let directory = temp_dir();
        let temporary = directory.join("partial.pdf");
        let output = directory.join("paper_compressed.pdf");
        fs::write(&temporary, b"%PDF-new").unwrap();
        fs::write(&output, b"original").unwrap();

        let published = publish_without_overwrite(&temporary, &output).unwrap();

        assert_eq!(published, directory.join("paper_compressed_2.pdf"));
        assert_eq!(fs::read(&output).unwrap(), b"original");
        assert_eq!(fs::read(published).unwrap(), b"%PDF-new");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn publish_collision_preserves_xlsx_extension() {
        let directory = temp_dir();
        let temporary = directory.join("report_converted.tmp-123-0.xlsx");
        let output = directory.join("report_converted.xlsx");
        fs::write(&temporary, b"PK\x03\x04new").unwrap();
        fs::write(&output, b"existing").unwrap();
        let published = publish_without_overwrite(&temporary, &output).unwrap();
        assert_eq!(published, directory.join("report_converted_2.xlsx"));
        assert_eq!(fs::read(&output).unwrap(), b"existing");
        assert!(fs::read(&published).unwrap().starts_with(b"PK\x03\x04"));
        let _ = fs::remove_dir_all(directory);
    }
}
