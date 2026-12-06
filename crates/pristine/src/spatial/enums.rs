use super::Kind;
use std::sync::OnceLock;

const FAMILIES: &[Kind] = &[
    Kind::EasingStyle,
    Kind::EasingDirection,
    Kind::KeyCode,
    Kind::FontWeight,
    Kind::FontStyle,
    Kind::Material,
    Kind::HighlightDepthMode,
    Kind::TextXAlignment,
    Kind::ApplyStrokeMode,
    Kind::BorderStrokePosition,
    Kind::TextYAlignment,
    Kind::HorizontalAlignment,
    Kind::VerticalAlignment,
    Kind::FillDirection,
    Kind::ScaleType,
    Kind::AutomaticSize,
    Kind::PartType,
    Kind::HumanoidStateType,
];

struct Item {
    family: Kind,
    code: i32,
    names: Vec<&'static str>,
}

fn items() -> &'static [Item] {
    static ITEMS: OnceLock<Vec<Item>> = OnceLock::new();
    ITEMS.get_or_init(|| {
        include_str!(concat!(env!("OUT_DIR"), "/enum_items.txt"))
            .lines()
            .map(|line| {
                let mut fields = line.split_ascii_whitespace();
                Item {
                    family: Kind::enum_family(fields.next().unwrap()).unwrap(),
                    code: fields.next().unwrap().parse().unwrap(),
                    names: fields.collect(),
                }
            })
            .collect()
    })
}

impl Kind {
    pub(crate) fn enum_family(name: &str) -> Option<Self> {
        FAMILIES.iter().copied().find(|family| family.name() == name)
    }

    pub(crate) fn enum_code(self, name: &str) -> Option<i32> {
        items()
            .iter()
            .find(|item| item.family == self && item.names.contains(&name))
            .map(|item| item.code)
    }

    pub(crate) fn has_enum_code(self, code: i32) -> bool {
        items()
            .iter()
            .any(|item| item.family == self && item.code == code)
    }

    pub(crate) fn default_enum_code(self) -> i32 {
        items()
            .iter()
            .find(|item| item.family == self)
            .map_or(0, |item| item.code)
    }

    pub(crate) fn enum_codes(self) -> Vec<i32> {
        items()
            .iter()
            .filter(|item| item.family == self)
            .map(|item| item.code)
            .collect()
    }
}
