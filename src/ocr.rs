//! Offline OCR from explicitly supplied images through a packaged Tesseract executable.
use crate::{common::*, media};
use file_lab::CancellationToken;
use gtk::{gio, glib, prelude::*};
use image::RgbaImage;
use std::{
    cell::RefCell,
    io::{Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

const MAX_TEXT: u64 = 1024 * 1024;
const BACKEND: &str = "/usr/bin/tesseract";

fn valid_language(language: &str) -> bool {
    !language.is_empty()
        && language.len() <= 80
        && language.split('+').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}
fn recognize(
    image: RgbaImage,
    language: &str,
    cancel: &CancellationToken,
    executable: &Path,
) -> Result<String, String> {
    if !valid_language(language) {
        return Err("Enter installed language codes, for example eng or eng+spa.".into());
    }
    if cancel.is_cancelled() {
        return Err("Extraction cancelled.".into());
    }
    // Flatten transparent pixels against white so hidden RGB cannot influence OCR.
    let mut image = image;
    for pixel in image.pixels_mut() {
        let a = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
        pixel[3] = 255;
    }
    let png = pixel_lab::encode_png(&image).map_err(|e| e.to_string())?;
    let mut input = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    input.write_all(&png).map_err(|e| e.to_string())?;
    let mut output = tempfile::tempfile().map_err(|e| e.to_string())?;
    let stdout = output.try_clone().map_err(|e| e.to_string())?;
    // No shell, no arbitrary executable or options from the GUI. Output is private
    // and bounded; discard stderr rather than displaying arbitrary backend messages.
    let mut child = Command::new(executable)
        .arg(input.path()).args(["stdout", "-l", language, "--psm", "3"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdin(Stdio::null()).stdout(Stdio::from(stdout)).stderr(Stdio::null())
        .spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound {
            "Install Tesseract OCR and the language pack (for Debian/Ubuntu: tesseract-ocr and tesseract-ocr-eng).".to_owned()
        } else { format!("Could not start the OCR backend: {e}") })?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let result = loop {
        let failure = if cancel.is_cancelled() {
            Some("Extraction cancelled.")
        } else if Instant::now() >= deadline {
            Some("Extraction exceeded the 30 second limit.")
        } else if output
            .metadata()
            .map(|m| m.len() > MAX_TEXT)
            .unwrap_or(true)
        {
            Some("OCR output exceeded the text limit or could not be read.")
        } else {
            None
        };
        if let Some(message) = failure {
            break Err(message.to_owned());
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break Ok(()),
            Ok(Some(_)) => {
                break Err(
                    "OCR failed. Verify that the selected language pack is installed.".into(),
                );
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(e) => break Err(format!("Could not check OCR worker: {e}")),
        }
    };
    // Always reap a failed or cancelled worker before returning and removing input.
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result?;
    output.rewind().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    output
        .take(MAX_TEXT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_TEXT {
        return Err("OCR output exceeded the text limit.".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "OCR output was not valid UTF-8.")?;
    if text.contains('\0') {
        return Err("OCR output contains invalid null characters.".into());
    }
    Ok(text)
}

pub fn page(note: &Notice) -> BoxUi {
    let (p, _) = crate::common::page(
        "Text extractor",
        "Read text from a chosen image, pasted screenshot or interactive desktop screenshot with local OCR. Nothing is uploaded or copied automatically.",
    );
    let group = section("Source image");
    let language = entry("Language codes, e.g. eng or eng+spa");
    language.set_text("eng");
    group.append(&field("Installed OCR languages", &language));
    let status = body(
        "Install the optional Tesseract OCR package and language packs if your distribution does not include them.",
    );
    let (panel, editor) = text_area(true, 250);
    let output = editor.buffer();
    editor.update_property(&[gtk::accessible::Property::Label("Recognized text")]);
    let copy = button("Copy text", "primary");
    copy.connect_clicked(glib::clone!(
        #[strong]
        note,
        #[weak]
        output,
        move |_| note.copy(&buffer_text(&output))
    ));
    let cancel = button("Cancel extraction", "");
    cancel.set_sensitive(false);
    let job = Rc::new(RefCell::new(None::<CancellationToken>));
    let controls = media::controls(
        &group,
        note,
        "Choose image",
        "Paste screenshot",
        true,
        glib::clone!(
            #[strong]
            job,
            #[weak]
            language,
            #[weak]
            cancel,
            #[weak]
            output,
            #[weak]
            status,
            move |image| {
                if job.borrow().is_some() {
                    status
                        .set_text("An extraction is in progress. Cancel it before starting again.");
                    return;
                }
                let lang = language.text().to_string();
                if !valid_language(&lang) {
                    status.set_text("Enter language codes like eng or eng+spa.");
                    return;
                }
                let token = CancellationToken::new();
                job.replace(Some(token.clone()));
                status.set_text("Extracting text locally…");
                cancel.set_sensitive(true);
                output.set_text("");
                glib::spawn_future_local(glib::clone!(
                    #[strong]
                    job,
                    #[weak]
                    cancel,
                    #[weak]
                    output,
                    #[weak]
                    status,
                    async move {
                        let result = gio::spawn_blocking(move || {
                            recognize(image, &lang, &token, Path::new(BACKEND))
                        })
                        .await;
                        job.take();
                        cancel.set_sensitive(false);
                        match result {
                            Ok(Ok(text)) => {
                                status.set_text(if text.trim().is_empty() {
                                    "No text recognized."
                                } else {
                                    "Review and edit the extracted text before copying."
                                });
                                output.set_text(&text);
                            }
                            Ok(Err(e)) => status.set_text(&e),
                            Err(_) => status.set_text("OCR worker failed."),
                        }
                    }
                ));
            }
        ),
    );
    cancel.connect_clicked(glib::clone!(
        #[strong]
        job,
        move |_| {
            if let Some(token) = job.borrow().as_ref() {
                token.cancel();
            }
        }
    ));
    p.connect_unrealize(move |_| {
        if let Some(token) = job.borrow().as_ref() {
            token.cancel();
        }
    });
    group.append(&controls);
    group.append(&cancel);
    p.append(&group);
    p.append(&status);
    p.append(&panel);
    p.append(&copy);
    wrapped(&p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_codes_cannot_be_options_or_paths() {
        for bad in [
            "",
            "-l",
            "eng+../spa",
            "eng++spa",
            "eng\n",
            "eng spa",
            "/tmp",
        ] {
            assert!(!valid_language(bad));
        }
        assert!(valid_language("eng+chi_sim"));
    }
    #[test]
    fn cancelled_or_missing_backend_is_an_error() {
        let image = RgbaImage::new(1, 1);
        let token = CancellationToken::new();
        token.cancel();
        assert!(
            recognize(image.clone(), "eng", &token, Path::new("/nonexistent"))
                .unwrap_err()
                .contains("cancelled")
        );
        assert!(
            recognize(
                image,
                "eng",
                &CancellationToken::new(),
                Path::new("/nonexistent")
            )
            .unwrap_err()
            .contains("Install Tesseract")
        );
    }
    #[test]
    fn real_ocr_fixture_when_backend_available() {
        let binary = std::env::var_os("PT_OCR_TEST_BINARY")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(BACKEND).to_owned());
        if !binary.is_file() {
            assert!(
                std::env::var_os("PT_REQUIRE_OCR").is_none(),
                "required Tesseract backend is missing"
            );
            eprintln!("Optional Tesseract not installed; real OCR fixture not run");
            return;
        }
        let image = pixel_lab::decode(
            include_bytes!("../tests/fixtures/ocr-text.png"),
            pixel_lab::Limits::default(),
        )
        .unwrap();
        let text = recognize(image, "eng", &CancellationToken::new(), &binary).unwrap();
        assert!(
            text.contains("LOCAL TEXT 123"),
            "unexpected OCR output: {text:?}"
        );
    }
}
