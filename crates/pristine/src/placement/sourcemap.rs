use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Instance {
    name: String,
    class_name: String,
    #[serde(default)]
    file_paths: Vec<PathBuf>,
    #[serde(default)]
    children: Vec<Instance>,
}

impl Instance {
    fn collect(
        self,
        ancestry: &mut Vec<String>,
        paths: &mut BTreeMap<Vec<String>, Vec<PathBuf>>,
    ) -> Result<(), String> {
        ancestry.push(self.name);
        if matches!(
            self.class_name.as_str(),
            "Script" | "LocalScript" | "ModuleScript"
        ) {
            let candidates = paths.entry(ancestry.clone()).or_default();
            for path in self.file_paths {
                if matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("lua" | "luau")
                ) {
                    if !path.is_absolute() {
                        return Err(format!(
                            "expected absolute source path for {ancestry:?}, got {}",
                            path.display()
                        ));
                    }
                    candidates.push(path);
                }
            }
        }
        for child in self.children {
            child.collect(ancestry, paths)?;
        }
        ancestry.pop();
        Ok(())
    }
}

pub(super) fn script_paths(project: &Path) -> Result<BTreeMap<Vec<String>, Vec<PathBuf>>, String> {
    let rojo = std::env::var_os("PRISTINE_ROJO").unwrap_or_else(|| "rojo".into());
    let context = || format!("rojo sourcemap for {}", project.display());
    let output = Command::new(&rojo)
        .args(["sourcemap", "--absolute"])
        .arg(project)
        .output()
        .map_err(|e| format!("{}: could not run {rojo:?}: {e}", context()))?;
    if !output.status.success() {
        return Err(format!(
            "{} ({}): {}",
            context(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let root: Instance = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("{}: invalid sourcemap JSON: {e}", context()))?;
    if root.class_name != "DataModel" {
        return Err(format!(
            "{}: expected a DataModel root, found {}",
            context(),
            root.class_name
        ));
    }
    let mut paths = BTreeMap::new();
    let mut ancestry = Vec::new();
    for child in root.children {
        child
            .collect(&mut ancestry, &mut paths)
            .map_err(|e| format!("{}: {e}", context()))?;
    }
    Ok(paths)
}
