use std::sync::Mutex;

pub type Pixels = (u32, u32, Vec<u8>);

type ScreenshotReply = Box<dyn FnOnce(Result<Pixels, String>) + Send>;

static SCREENSHOTS: Mutex<Vec<ScreenshotReply>> = Mutex::new(Vec::new());

pub fn request_screenshot(reply: impl FnOnce(Result<Pixels, String>) + Send + 'static) {
    if let Ok(mut waiting) = SCREENSHOTS.lock() {
        waiting.push(Box::new(reply));
    }
}

pub(crate) fn take() -> Option<ScreenshotReply> {
    let waiting = std::mem::take(&mut *SCREENSHOTS.lock().ok()?);
    if waiting.is_empty() {
        return None;
    }
    Some(Box::new(move |result| {
        let mut replies = waiting.into_iter();
        if let Some(last) = replies.next_back() {
            for reply in replies {
                reply(result.clone());
            }
            last(result);
        }
    }))
}

pub fn encode_png(pixels: &Pixels) -> Result<Vec<u8>, String> {
    let (width, height, rgba) = pixels;
    let image = image::RgbaImage::from_raw(*width, *height, rgba.clone())
        .ok_or_else(|| "the frame's size and pixels disagree".to_owned())?;
    let mut bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(bytes.into_inner())
}
