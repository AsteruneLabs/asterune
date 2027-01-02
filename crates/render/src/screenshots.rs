use std::sync::Mutex;

pub type Pixels = (u32, u32, Vec<u8>);

pub(crate) type ScreenshotReply = Box<dyn FnOnce(Result<Pixels, String>) + Send>;

static FRAMES: Mutex<Vec<ScreenshotReply>> = Mutex::new(Vec::new());
static VIEWS: Mutex<Vec<ScreenshotReply>> = Mutex::new(Vec::new());

pub fn request_screenshot(reply: impl FnOnce(Result<Pixels, String>) + Send + 'static) {
    request(&FRAMES, Box::new(reply));
}

/// The next frame's 3D view, without the interface, grid and outlines over it.
pub fn request_view_picture(reply: impl FnOnce(Result<Pixels, String>) + Send + 'static) {
    request(&VIEWS, Box::new(reply));
}

pub(crate) fn take() -> Option<ScreenshotReply> {
    take_from(&FRAMES)
}

pub(crate) fn take_view() -> Option<ScreenshotReply> {
    take_from(&VIEWS)
}

fn request(queue: &Mutex<Vec<ScreenshotReply>>, reply: ScreenshotReply) {
    if let Ok(mut waiting) = queue.lock() {
        waiting.push(reply);
    }
}

fn take_from(queue: &Mutex<Vec<ScreenshotReply>>) -> Option<ScreenshotReply> {
    let waiting = std::mem::take(&mut *queue.lock().ok()?);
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
