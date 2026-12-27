//! A previous green run is an optimization, never a prerequisite. A cached
//! selection cannot bypass loading, checking, verification or tool identity.
use crate::{
    identity,
    test_v1::{self, Options, Report},
};
use pristine::{Module, TestDependencies};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const LIMIT: u64 = 16 * 1024 * 1024;
type Cases = Vec<(usize, String)>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Baseline {
    version: u8,
    context: String,
    structure: String,
    cases: Cases,
    checksum: String,
}

fn sha(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data.as_ref()))
}

impl Baseline {
    fn checksum(&self) -> String {
        sha(
            serde_json::to_vec(&(self.version, &self.context, &self.structure, &self.cases))
                .unwrap(),
        )
    }

    fn load(path: &Path) -> Result<Self, &'static str> {
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err("missing"),
            Err(_) => return Err("unavailable"),
        };
        if !meta.is_file() || meta.len() > LIMIT {
            return Err("unavailable");
        }
        let mut data = Vec::new();
        fs::File::open(path)
            .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut data))
            .map_err(|_| "unavailable")?;
        if data.len() as u64 > LIMIT {
            return Err("unavailable");
        }
        let entry: Self = serde_json::from_slice(&data).map_err(|_| "corrupt")?;
        if entry.version != 1 || entry.checksum() != entry.checksum {
            return Err("corrupt");
        }
        Ok(entry)
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let directory = path.parent().unwrap();
        fs::create_dir_all(directory)?;
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("test baseline exceeds size limit"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        temp.write_all(&bytes)?;
        temp.persist(path)?;
        Ok(())
    }
}

struct Selection {
    indices: Vec<usize>,
    reason: &'static str,
    cache: Option<(PathBuf, Baseline)>,
}

fn select(
    path: &Path,
    options: Options<'_>,
    deps: &TestDependencies,
) -> Result<Selection, &'static str> {
    let directory = match env::var_os("PRISTINE_TEST_CACHE") {
        Some(dir) if dir.is_empty() || dir == "off" => return Err("disabled"),
        Some(dir) => PathBuf::from(dir),
        None => pristine::project::user_cache_dir()
            .ok_or("unavailable")?
            .join("affected-v1"),
    };
    if fs::symlink_metadata(&directory).is_ok_and(|meta| !meta.is_dir()) {
        return Err("unavailable");
    }
    let input = path.canonicalize().map_err(|_| "unavailable")?;
    let key = sha(input.as_os_str().as_encoded_bytes());
    let settings = options.settings();
    let namespace = sha(json!([key, settings]).to_string());
    let file = directory.join(format!("{namespace}.json"));
    let tools = identity::test_tools(options.use_lune).map_err(|_| "unavailable")?;
    // Resolved asset IDs are part of deps.structure. Track an edit even
    // when the game does not yet use the corresponding asset in a function.
    let assets = if input.is_dir() {
        let manifest = input.join("assets.json");
        match fs::symlink_metadata(&manifest) {
            Ok(meta) if meta.is_file() => {
                Some(identity::digest(&manifest).map_err(|_| "unavailable")?)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            _ => return Err("unavailable"),
        }
    } else {
        None
    };
    let context = sha(json!([namespace, tools, assets]).to_string());
    let mut entry = Baseline {
        version: 1,
        context,
        structure: deps.structure.clone(),
        cases: deps.cases.clone(),
        checksum: String::new(),
    };
    entry.checksum = entry.checksum();
    let mut indices: Vec<_> = deps.cases.iter().map(|(i, _)| *i).collect();
    let reason = match Baseline::load(&file) {
        Err("unavailable") => return Err("unavailable"),
        Err(why) => why,
        Ok(old) if old.context != entry.context || old.structure != entry.structure => {
            "invalidated"
        }
        Ok(old) if !old.cases.iter().map(|(i, _)| i).eq(indices.iter()) => "invalidated",
        Ok(old) => {
            indices.clear();
            for ((i, now), (_, then)) in entry.cases.iter().zip(&old.cases) {
                if now != then || deps.always.binary_search(i).is_ok() {
                    indices.push(*i);
                }
            }
            if indices.is_empty() {
                "unchanged"
            } else {
                "changed"
            }
        }
    };
    Ok(Selection {
        indices,
        reason,
        cache: Some((file, entry)),
    })
}

pub(super) fn run(m: &Module, path: &Path, options: Options<'_>) -> Report {
    let deps = m.test_dependencies(options.filter, options.root_only);
    let fallback = |reason| Selection {
        indices: m
            .test_cases(options.filter, options.root_only)
            .into_iter()
            .map(|case| case.index)
            .collect(),
        reason,
        cache: None,
    };
    let selected = deps.as_ref().map_or_else(
        || fallback("unknown"),
        |d| select(path, options, d).unwrap_or_else(fallback),
    );
    let eligible = deps
        .as_ref()
        .map_or(selected.indices.len(), |d| d.cases.len());
    // --fail-empty checks the requested scope. A fully cached nonempty
    // selection has no tests to execute and can be replayed as such.
    let mut report = test_v1::run(
        m,
        path,
        Options {
            indices: selected.cache.as_ref().map(|_| selected.indices.as_slice()),
            fail_empty: options.fail_empty && (eligible == 0 || !selected.indices.is_empty()),
            ..options
        },
    );
    let cache = match &selected.cache {
        None if selected.reason == "disabled" => "disabled",
        None => "unavailable",
        Some(_) if report.outcome != "ok" => "unchanged",
        Some(_) if selected.reason == "unchanged" => "hit",
        Some((file, entry)) if entry.save(file).is_ok() => "saved",
        Some(_) => "unavailable",
    };
    report.result["affected"] = json!({
        "require_nonempty":options.fail_empty,
        "eligible":eligible,"skipped":eligible-selected.indices.len(),"reason":selected.reason,"cache":cache,
        "shared":deps.as_ref().map(|d| d.shared.len()).unwrap_or_default(),
        "conservative":deps.as_ref().map(|d|d.conservative.len()).unwrap_or_default(),
        "always":deps.as_ref().map(|d|d.always.len()).unwrap_or_default(),
    });
    report
}
