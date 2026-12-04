/// Linked dependencies share the guard even when only their caller opens a profile scope.
pub(super) fn runtime(linked: bool, task_host: bool, profiled: bool, control: bool) -> String {
    if !profiled && !control {
        return String::new();
    }
    let mut source = String::new();
    if linked {
        source.push_str("local function profile_guards() return state.task_state end\n");
    } else {
        if profiled {
            // Standalone modules use the scheduler's guard implementation even before
            // a task host is installed, or when the program never uses the scheduler.
            let (_, guards) = crate::tasks::LUAU
                .split_once("--@profile_guards\n")
                .unwrap();
            let (guards, _) = guards.split_once("--@end_profile_guards").unwrap();
            source.push_str("local profile_fallback = (function()\n");
            source.push_str(include_str!("../profile_host_capture.luau"));
            source.push_str(guards);
            source.push_str("return {guarded = guarded, controlExit = controlExit, profileCall = profileCall}\nend)()\n");
        } else {
            source.push_str("local profile_fallback = {guarded = pcall, controlExit = function(reason: any): any return reason end}\n");
        }
        source.push_str(if task_host {
            "local function profile_guards(): any\n    if task_state.guarded then return task_state end\n    return profile_fallback\nend\n"
        } else {
            "local function profile_guards() return profile_fallback end\n"
        });
    }
    if profiled {
        source.push_str(if linked {
            include_str!("../profile_roblox.luau")
        } else {
            include_str!("../profile_host.luau")
        });
        source.push_str(include_str!("../profile_scope.luau"));
    }
    source
}
