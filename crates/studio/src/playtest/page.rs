use std::cell::Cell;
use std::collections::BTreeMap;
use std::process::Command;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};
use web_sys::HtmlCanvasElement;

use super::output::LineRouter;
use super::process::Ending;

#[wasm_bindgen(module = "/src/web/play.js")]
extern "C" {
    #[wasm_bindgen(js_name = openGame)]
    fn open_game(
        number: u32,
        label: &str,
        arguments: &str,
        environment: &str,
        hear: &Closure<dyn Fn(JsValue)>,
        drew: &Closure<dyn Fn()>,
    );
    #[wasm_bindgen(js_name = closeGame)]
    fn close_game(number: u32);
    #[wasm_bindgen(js_name = sayToGame)]
    fn say_to_game(number: u32, line: &str);
    #[wasm_bindgen(js_name = gameCanvas)]
    pub(super) fn canvas(label: &str) -> Option<HtmlCanvasElement>;
    #[wasm_bindgen(js_name = gameDrawn)]
    pub(super) fn drawn(label: &str) -> f64;
}

pub(super) struct Game {
    number: u32,
    ended: Rc<Cell<Option<Ending>>>,
    _hear: Closure<dyn Fn(JsValue)>,
    _drew: Closure<dyn Fn()>,
}

impl Game {
    pub(super) fn start(command: &Command, label: &str, router: LineRouter) -> Self {
        thread_local! {
            static STARTED: Cell<u32> = const { Cell::new(0) };
        }
        let number = STARTED.get() + 1;
        STARTED.set(number);
        let arguments: Vec<String> = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        let environment: BTreeMap<String, String> = command
            .get_envs()
            .filter_map(|(name, value)| {
                let value = value?.to_string_lossy().into_owned();
                Some((name.to_string_lossy().into_owned(), value))
            })
            .collect();
        let ended = Rc::new(Cell::new(None));
        let hear = Closure::<dyn Fn(JsValue)>::new({
            let ended = Rc::clone(&ended);
            move |message: JsValue| {
                let said = |name: &str| {
                    js_sys::Reflect::get(&message, &name.into())
                        .ok()
                        .and_then(|value| value.as_string())
                };
                if let Some(line) = said("line") {
                    router.route(line, false);
                }
                if let Some(failure) = said("over") {
                    if !failure.is_empty() {
                        router.route(format!("error: {failure}"), true);
                    }
                    ended.set(Some(if failure.is_empty() {
                        Ending::Finished
                    } else {
                        Ending::Failed
                    }));
                }
            }
        });
        let drew = Closure::<dyn Fn()>::new({
            let label = label.to_owned();
            move || super::embed::show_frame(&label)
        });
        open_game(
            number,
            label,
            &serde_json::json!(arguments).to_string(),
            &serde_json::json!(environment).to_string(),
            &hear,
            &drew,
        );
        Self {
            number,
            ended,
            _hear: hear,
            _drew: drew,
        }
    }

    pub(super) fn number(&self) -> u32 {
        self.number
    }

    pub(super) fn control(&self, line: &str) -> bool {
        say_to_game(self.number, line);
        true
    }

    pub(super) fn ended(&self) -> Option<Ending> {
        self.ended.get()
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        close_game(self.number);
    }
}
