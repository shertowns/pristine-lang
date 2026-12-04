//! Structured concurrency ABI for generated modules and host adapters.
//! Install this source as a shared Luau module and inject a FIFO enqueue function
//! which runs callbacks on a later turn. The host owns yielding engine calls.
//! Source lowering for spawn, detach, scope drains, defer and await is pending.
pub const LUAU: &str = include_str!("tasks.luau");
