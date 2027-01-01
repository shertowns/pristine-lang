use super::*;

// Include the full prelude when deciding whether to split. Installers
// reserve space for their own type aliases and selected runtime helpers.
const SCRIPT_BUDGET: usize = 240 * 1024;
const FUNCTION_BUDGET: usize = 128 * 1024;

pub(super) enum Chunk<'a> {
    Whole,
    Measure(&'a mut Plan),
    Coordinator(&'a Plan, &'a str),
    Installer(&'a Group),
}

#[derive(Default)]
pub(super) struct Plan {
    groups: Vec<Group>,
    pub hosts: HashSet<String>,
    pub units: BTreeSet<(usize, String)>,
}

pub(super) struct Group {
    pub name: String,
    pub functions: std::ops::Range<usize>,
    cost: usize,
}

impl Plan {
    pub fn record(&mut self, position: usize, body: &str, workers: &[String]) {
        // Short, branch-heavy functions can exhaust Solver V2 well below
        // the byte limit. Charge at least 64 bytes per line, bounding each
        // group to 2,048 generated lines, including wrappers and workers.
        let mut bytes = body.len();
        let mut lines = body.lines().count();
        for worker in workers {
            bytes += worker.len();
            lines += worker.lines().count();
        }
        let cost = bytes.max(lines * 64);
        if let Some(group) = self.groups.last_mut() {
            if group.cost + cost <= FUNCTION_BUDGET {
                group.functions.end = position + 1;
                group.cost += cost;
                return;
            }
        }
        self.groups.push(Group {
            name: placement::chunk_name(self.groups.len() + 1),
            functions: position..position + 1,
            cost,
        });
    }

    pub fn install(&self, out: &mut String, slot: &str) {
        // Each installer captures these package-private values at install
        // time, before the next package initializes its own set.
        out.push_str("state.package = {signals = {}, failure = table.freeze({}), empty_array = table.freeze({})");
        if !self.units.is_empty() {
            out.push_str(", units = UE_values");
        }
        out.push_str("}\n");
        for group in &self.groups {
            emitln!(
                out,
                "require({slot}:WaitForChild(\"{}\"))(state)",
                group.name
            );
        }
    }
}

impl Module {
    pub(crate) fn emit_linked_chunks(
        &self,
        options: EmitOptions,
        part: &placement::Part<'_>,
        slot_path: &str,
    ) -> Result<(String, Vec<(String, String)>)> {
        let emit = |chunk: Chunk<'_>| {
            self.emit_reported(
                Target::Module,
                options,
                Destination::Linked(part),
                false,
                false,
                chunk,
            )
            .map(|(code, ..)| code)
        };
        let mut plan = Plan::default();
        let whole = emit(Chunk::Measure(&mut plan))?;
        // One large function has no safe internal boundary. Moving it
        // alone can still separate it from a large runtime prelude.
        if plan.groups.is_empty() || (whole.len() <= SCRIPT_BUDGET && plan.groups.len() == 1) {
            return Ok((whole, Vec::new()));
        }
        // Repeat ordinary lowering for each group so helper selection, type
        // aliases and diagnostics all come from the original typed module.
        let coordinator = emit(Chunk::Coordinator(&plan, slot_path))?;
        let mut children = Vec::with_capacity(plan.groups.len());
        for group in &plan.groups {
            children.push((group.name.clone(), emit(Chunk::Installer(group))?));
        }
        Ok((coordinator, children))
    }
}
