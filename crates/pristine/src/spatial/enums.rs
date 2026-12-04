use super::Kind;
use std::sync::OnceLock;

const FAMILIES: [Kind; 5] = [
    Kind::EasingStyle,
    Kind::EasingDirection,
    Kind::KeyCode,
    Kind::FontWeight,
    Kind::FontStyle,
];

struct Item {
    family: Kind,
    code: i32,
    names: Vec<&'static str>,
}

fn items() -> &'static [Item] {
    static ITEMS: OnceLock<Vec<Item>> = OnceLock::new();
    ITEMS.get_or_init(|| {
        include_str!("../../bindings/enum_items.txt")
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
        FAMILIES.into_iter().find(|family| family.name() == name)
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
}
