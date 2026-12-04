import Pristine
import Pristine.SchedulerExamples
import Pristine.ScopeCloseExamples

#print axioms Pristine.progress
#print axioms Pristine.preservation
#print axioms Pristine.effect_context_soundness
#print axioms Pristine.conservation
#print axioms Pristine.prefix_resource_safety
#print axioms Pristine.scope_exit
#print axioms Pristine.exit_releases_owned

#print axioms Pristine.Scheduler.engine_exclusive
#print axioms Pristine.Scheduler.no_user_effect
#print axioms Pristine.Scheduler.drain_refines
#print axioms Pristine.Scheduler.late_disposed_once
#print axioms Pristine.Scheduler.publication_safe
#print axioms Pristine.Scheduler.completed_children
#print axioms Pristine.Scheduler.execution_trace
#print axioms Pristine.Scheduler.execution_late_disposal
#print axioms Pristine.Scheduler.scope_balance
#print axioms Pristine.Scheduler.history_balance
#print axioms Pristine.Scheduler.scope_at_most_once
#print axioms Pristine.Scheduler.child_settles
#print axioms Pristine.Scheduler.eventual_late_disposal
#print axioms Pristine.Scheduler.scope_completes
#print axioms Pristine.Scheduler.Examples.blocked_engine
#print axioms Pristine.Scheduler.Examples.held_engine_schedule
#print axioms Pristine.Scheduler.Examples.duplicate_host_id
#print axioms Pristine.Scheduler.parentAge_after
#print axioms Pristine.Scheduler.drain_causes
#print axioms Pristine.Scheduler.final_close_completes
#print axioms Pristine.Scheduler.Examples.last_child_then_parent
#print axioms Pristine.Scheduler.Examples.return_or_reraise
#print axioms Pristine.Scheduler.Examples.pending_parent
#print axioms Pristine.Scheduler.close_releases_nodup
#print axioms Pristine.Scheduler.Examples.disjoint_close_releases
#print axioms Pristine.Scheduler.Examples.duplicate_initial_close_id
