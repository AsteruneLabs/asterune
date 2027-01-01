use std::sync::OnceLock;

use crate::instance::ClassId;

pub trait Class: Copy + 'static {
    const NAME: &'static str;
    type Family: Class;

    fn matches(class: ClassId) -> bool;
}

fn table(name: &'static str, cell: &'static OnceLock<Vec<bool>>, class: ClassId) -> bool {
    let table = cell.get_or_init(|| {
        let size = ClassId::ALL
            .iter()
            .map(|class| *class as usize + 1)
            .max()
            .unwrap_or(0);
        let mut table = vec![false; size];
        for class in ClassId::ALL {
            table[*class as usize] = class.is_a(name);
        }
        table
    });
    table.get(class as usize).copied().unwrap_or(false)
}

macro_rules! classes {
    ($($(#[$doc:meta])* $marker:ident => $family:ident;)*) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
            pub struct $marker;

            impl Class for $marker {
                const NAME: &'static str = stringify!($marker);
                type Family = $family;

                fn matches(class: ClassId) -> bool {
                    static TABLE: OnceLock<Vec<bool>> = OnceLock::new();
                    table(stringify!($marker), &TABLE, class)
                }
            }
        )*
    };
}

classes! {
    Instance => Instance;
    Object => Object;
    Folder => Instance;
    PlayerUI => Instance;
    RemoteEvent => Instance;
    BindableEvent => Instance;
    BindableFunction => Instance;
    RemoteFunction => Instance;
    ScreenGui => Instance;
    Weld => Instance;
    BillboardGui => Instance;
    Camera => Instance;
    Terrain => Instance;
    Animation => Instance;
    KeyframeSequence => Instance;
    AnimationGraph => Instance;
    Sound => Instance;
    SoundGroup => Instance;
    GuiObject => GuiObject;
    Frame => GuiObject;
    TextLabel => GuiObject;
    TextButton => GuiObject;
    TextBox => GuiObject;
    ImageLabel => GuiObject;
    ImageButton => GuiObject;
    SurfaceShader => Instance;
    MaterialVariant => Instance;
    ParticleEmitter => Instance;
    ParticleOperator => Instance;
    GuiShader => Instance;
    Keyframe => Instance;
    Pose => Instance;
    ModuleScript => Instance;
}
