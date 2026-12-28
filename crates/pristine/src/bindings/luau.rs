//! Generate a host-side Luau module without issuing engine calls at import time.
//! Share wrappers per declaration instead of expanding Object and Instance on
//! every receiver. Script capabilities and realm checks still apply in Roblox.
use super::api::{Access, Api, Class, Member};
use crate::strings::luau_literal as quote;
use std::collections::BTreeSet;
use std::fmt::Write;

fn declaration(out: &mut String, owner: &Class, m: &Member, plugin: bool) {
    // A shadowing declaration always masks the ancestor, even when all of
    // its accesses are forbidden. Values are data, never Luau source text.
    let mut ops = String::new();
    for &access in m.accesses() {
        if m.restriction_for(access, plugin).is_none() {
            ops.push(match access {
                Access::Read => 'r',
                Access::Write => 'w',
                Access::Call => 'm',
                Access::Connect => 'e',
                Access::Install => 'c',
            });
        }
    }
    write!(out, "    [ {} ] = {{{}", quote(&m.name), quote(&ops)).unwrap();
    if ops == "m" {
        let max = if m.variadic() {
            -1
        } else {
            m.parameters.len() as i64
        };
        write!(out, ", {}, {max}", m.required_args(&owner.name)).unwrap();
    }
    out.push_str("},\n");
}

fn class(out: &mut String, api: &Api, cls: &Class, single: bool, plugin: bool) {
    let parent = if single || cls.superclass == "<<<ROOT>>>" {
        "nil".into()
    } else {
        quote(&cls.superclass)
    };
    writeln!(
        out,
        "declare({}, {parent}, {}, {}, {{",
        quote(&cls.name),
        cls.service(),
        cls.creatable()
    )
    .unwrap();
    if single {
        for (owner, m) in api.members(&cls.name).values() {
            declaration(out, owner, m, plugin);
        }
    } else {
        for m in &cls.members {
            declaration(out, cls, m, plugin);
        }
    }
    out.push_str("})\n");
}

pub fn generate(api: &Api, receiver: Option<&str>) -> Result<String, String> {
    generate_for(api, receiver, false)
}

pub fn generate_for(api: &Api, receiver: Option<&str>, plugin: bool) -> Result<String, String> {
    let mut out = String::from(include_str!("native.luau"));
    if let Some(name) = receiver {
        class(&mut out, api, api.require_class(name)?, true, plugin);
    } else {
        let mut seen = BTreeSet::new();
        for cls in &api.classes {
            let chain: Vec<_> = api
                .ancestors(&cls.name)
                .take_while(|c| !seen.contains(c.name.as_str()))
                .collect();
            for c in chain.into_iter().rev() {
                if !seen.insert(c.name.as_str()) {
                    return Err(format!("cyclic class hierarchy at {}", c.name));
                }
                class(&mut out, api, c, false, plugin);
            }
        }
        for family in &api.enums {
            writeln!(out, "enums[{}] = {{", quote(&family.name)).unwrap();
            let canonical: BTreeSet<_> = family.items.iter().map(|i| i.name.as_str()).collect();
            let mut aliases = BTreeSet::new();
            for item in &family.items {
                writeln!(out, "    [{}] = {},", quote(&item.name), item.value).unwrap();
                for alias in &item.legacy_names {
                    if !canonical.contains(alias.as_str()) && aliases.insert(alias) {
                        writeln!(out, "    [{}] = {},", quote(alias), item.value).unwrap();
                    }
                }
            }
            out.push_str("}\n");
        }
    }
    writeln!(
        out,
        "return {{classes = classes, enums = enums, build = {}, api_sha256 = {}}}",
        quote(&api.build),
        quote(&api.api_sha256)
    )
    .unwrap();
    Ok(out)
}
