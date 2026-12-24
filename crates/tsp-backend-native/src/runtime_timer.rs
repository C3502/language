//! Runtime helpers for the `Timer` API in `std/async` (1.15.7).
//!
//! Timers reuse the internal event-loop timer list (`@tsp_set_timeout` /
//! `@tsp_clear_timeout`) while exposing disposable, promise-based and
//! asynchronous-iterable semantics to user code.

pub(crate) fn timer_runtime_ir() -> &'static str {
    TIMER_IR
}

const TIMER_IR: &str = r#"
; ===== Timer (std/async 1.15.7) =====
@.tsp_aborted_err_str = private unnamed_addr constant [8 x i8] c"Aborted\00"
@.tsp_timer_timeout_err_str = private unnamed_addr constant [20 x i8] c"Operation timed out\00"

define internal i64 @tsp_timer_abort_error(i64 %reason) {
entry:
  %has = icmp ne i64 %reason, 0
  br i1 %has, label %use_reason, label %make_error
use_reason:
  ret i64 %reason
make_error:
  %err = call i64 @tsp_error_new(ptr @.tsp_aborted_err_str, i64 0)
  ret i64 %err
}

define internal i64 @tsp_timer_fire_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %tslot = getelementptr inbounds i64, ptr %env, i64 2
  %word = load i64, ptr %tslot
  %p = inttoptr i64 %word to ptr
  %aslot = getelementptr inbounds i64, ptr %p, i64 2
  store i64 0, ptr %aslot
  %hslot = getelementptr inbounds i64, ptr %p, i64 3
  store i64 0, ptr %hslot
  %cbslot = getelementptr inbounds i64, ptr %p, i64 4
  %cb = load i64, ptr %cbslot
  %ignored = call i64 @tsp_call_handler(i64 %cb, i64 0, ptr null)
  ret i64 0
}

define internal void @tsp_timer_schedule(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %hslot = getelementptr inbounds i64, ptr %p, i64 3
  %old = load i64, ptr %hslot
  %has_old = icmp ne i64 %old, 0
  br i1 %has_old, label %clear_old, label %make
clear_old:
  call void @tsp_clear_timeout(i64 %old)
  store i64 0, ptr %hslot
  br label %make
make:
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_fire_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %word, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %dslot = getelementptr inbounds i64, ptr %p, i64 1
  %delay = load i64, ptr %dslot
  %handle = call i64 @tsp_set_timeout(i64 %closw, i64 %delay, i64 0)
  store i64 %handle, ptr %hslot
  %aslot = getelementptr inbounds i64, ptr %p, i64 2
  store i64 1, ptr %aslot
  ret void
}

define internal i64 @tsp_timer_new(i64 %delay, i64 %callback) {
entry:
  %p = call ptr @tsp_alloc(i64 40)
  store i64 -9000000000000000003, ptr %p
  %dslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %delay, ptr %dslot
  %aslot = getelementptr inbounds i64, ptr %p, i64 2
  store i64 0, ptr %aslot
  %hslot = getelementptr inbounds i64, ptr %p, i64 3
  store i64 0, ptr %hslot
  %cslot = getelementptr inbounds i64, ptr %p, i64 4
  store i64 %callback, ptr %cslot
  %word = ptrtoint ptr %p to i64
  call void @tsp_timer_schedule(i64 %word)
  ret i64 %word
}

define internal void @tsp_timer_dispose(i64 %word) {
entry:
  %is_zero = icmp eq i64 %word, 0
  br i1 %is_zero, label %done, label %check
check:
  %p = inttoptr i64 %word to ptr
  %tag = load i64, ptr %p
  %is_timer = icmp eq i64 %tag, -9000000000000000003
  br i1 %is_timer, label %clear, label %done
clear:
  %hslot = getelementptr inbounds i64, ptr %p, i64 3
  %handle = load i64, ptr %hslot
  %has_handle = icmp ne i64 %handle, 0
  br i1 %has_handle, label %do_clear, label %deactivate
do_clear:
  call void @tsp_clear_timeout(i64 %handle)
  store i64 0, ptr %hslot
  br label %deactivate
deactivate:
  %aslot = getelementptr inbounds i64, ptr %p, i64 2
  store i64 0, ptr %aslot
  ret void
done:
  ret void
}

define internal i64 @tsp_timer_active(i64 %word) {
entry:
  %is_zero = icmp eq i64 %word, 0
  br i1 %is_zero, label %ret_zero, label %check
check:
  %p = inttoptr i64 %word to ptr
  %tag = load i64, ptr %p
  %is_timer = icmp eq i64 %tag, -9000000000000000003
  br i1 %is_timer, label %read, label %ret_zero
read:
  %aslot = getelementptr inbounds i64, ptr %p, i64 2
  %v = load i64, ptr %aslot
  ret i64 %v
ret_zero:
  ret i64 0
}

define internal void @tsp_timer_reset(i64 %word, i64 %has_ms, i64 %ms) {
entry:
  %has = icmp ne i64 %has_ms, 0
  %neg = icmp slt i64 %ms, 0
  %bad = and i1 %has, %neg
  br i1 %bad, label %trap, label %check
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_timeout_str)
  unreachable
check:
  %is_zero = icmp eq i64 %word, 0
  br i1 %is_zero, label %done, label %update
update:
  %p = inttoptr i64 %word to ptr
  %tag = load i64, ptr %p
  %is_timer = icmp eq i64 %tag, -9000000000000000003
  br i1 %is_timer, label %apply, label %done
apply:
  br i1 %has, label %set_delay, label %reschedule
set_delay:
  %dslot = getelementptr inbounds i64, ptr %p, i64 1
  store i64 %ms, ptr %dslot
  br label %reschedule
reschedule:
  call void @tsp_timer_schedule(i64 %word)
  ret void
done:
  ret void
}

define internal i64 @tsp_timer_sleep_resolve_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %oslot = getelementptr inbounds i64, ptr %env, i64 2
  %out = load i64, ptr %oslot
  call void @tsp_settle_resolve(i64 %out, i64 0)
  ret i64 0
}

define internal i64 @tsp_timer_sleep_timer_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %swslot = getelementptr inbounds i64, ptr %env, i64 2
  %sw = load i64, ptr %swslot
  %state = inttoptr i64 %sw to ptr
  %donep = getelementptr inbounds i64, ptr %state, i64 3
  %done = load i64, ptr %donep
  %already = icmp ne i64 %done, 0
  br i1 %already, label %ret_zero, label %first
first:
  store i64 1, ptr %donep
  %hslot = getelementptr inbounds i64, ptr %state, i64 1
  %handle = load i64, ptr %hslot
  %has_h = icmp ne i64 %handle, 0
  br i1 %has_h, label %clear_h, label %check_reg
clear_h:
  call void @tsp_clear_timeout(i64 %handle)
  store i64 0, ptr %hslot
  br label %check_reg
check_reg:
  %rslot = getelementptr inbounds i64, ptr %state, i64 2
  %regw = load i64, ptr %rslot
  %has_r = icmp ne i64 %regw, 0
  br i1 %has_r, label %deact, label %resolve
deact:
  %regp = inttoptr i64 %regw to ptr
  %aslot = getelementptr inbounds i64, ptr %regp, i64 2
  store i64 0, ptr %aslot
  store i64 0, ptr %rslot
  br label %resolve
resolve:
  %oslot = getelementptr inbounds i64, ptr %state, i64 0
  %out = load i64, ptr %oslot
  call void @tsp_settle_resolve(i64 %out, i64 0)
  ret i64 0
ret_zero:
  ret i64 0
}

define internal i64 @tsp_timer_sleep_abort_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %swslot = getelementptr inbounds i64, ptr %env, i64 2
  %sw = load i64, ptr %swslot
  %state = inttoptr i64 %sw to ptr
  %donep = getelementptr inbounds i64, ptr %state, i64 3
  %done = load i64, ptr %donep
  %already = icmp ne i64 %done, 0
  br i1 %already, label %ret_zero, label %first
first:
  store i64 1, ptr %donep
  %hslot = getelementptr inbounds i64, ptr %state, i64 1
  %handle = load i64, ptr %hslot
  %has_h = icmp ne i64 %handle, 0
  br i1 %has_h, label %clear_h, label %check_reg
clear_h:
  call void @tsp_clear_timeout(i64 %handle)
  store i64 0, ptr %hslot
  br label %check_reg
check_reg:
  %rslot = getelementptr inbounds i64, ptr %state, i64 2
  %regw = load i64, ptr %rslot
  %has_r = icmp ne i64 %regw, 0
  br i1 %has_r, label %deact, label %reject
deact:
  %regp = inttoptr i64 %regw to ptr
  %aslot = getelementptr inbounds i64, ptr %regp, i64 2
  store i64 0, ptr %aslot
  store i64 0, ptr %rslot
  br label %reject
reject:
  %reason = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  %err = call i64 @tsp_timer_abort_error(i64 %reason)
  %oslot = getelementptr inbounds i64, ptr %state, i64 0
  %out = load i64, ptr %oslot
  call void @tsp_settle_reject(i64 %out, i64 %err)
  ret i64 0
ret_zero:
  ret i64 0
}

define internal i64 @tsp_timer_sleep(i64 %ms, i64 %signal) {
entry:
  %neg = icmp slt i64 %ms, 0
  br i1 %neg, label %trap, label %check_signal
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_timeout_str)
  unreachable
check_signal:
  %out = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %no_sig = icmp eq i64 %signal, 0
  br i1 %no_sig, label %no_signal, label %with_signal
no_signal:
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_sleep_resolve_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %out, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %ignored = call i64 @tsp_set_timeout(i64 %closw, i64 %ms, i64 0)
  ret i64 %out
with_signal:
  %ab = call i64 @tsp_abort_signal_aborted(i64 %signal)
  %is_ab = icmp ne i64 %ab, 0
  br i1 %is_ab, label %pre_aborted, label %schedule_signal
pre_aborted:
  %reason0 = call i64 @tsp_abort_signal_reason(i64 %signal)
  %err0 = call i64 @tsp_timer_abort_error(i64 %reason0)
  call void @tsp_settle_reject(i64 %out, i64 %err0)
  ret i64 %out
schedule_signal:
  %state = call ptr @tsp_alloc(i64 32)
  store i64 %out, ptr %state
  %s1 = getelementptr inbounds i64, ptr %state, i64 1
  store i64 0, ptr %s1
  %s2 = getelementptr inbounds i64, ptr %state, i64 2
  store i64 0, ptr %s2
  %s3 = getelementptr inbounds i64, ptr %state, i64 3
  store i64 0, ptr %s3
  %statew = ptrtoint ptr %state to i64
  %tclos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_sleep_timer_thunk, ptr %tclos
  %tc1 = getelementptr inbounds i64, ptr %tclos, i64 1
  store i64 1, ptr %tc1
  %tc2 = getelementptr inbounds i64, ptr %tclos, i64 2
  store i64 %statew, ptr %tc2
  %tclosw = ptrtoint ptr %tclos to i64
  %handle = call i64 @tsp_set_timeout(i64 %tclosw, i64 %ms, i64 0)
  store i64 %handle, ptr %s1
  %aclos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_sleep_abort_thunk, ptr %aclos
  %ac1 = getelementptr inbounds i64, ptr %aclos, i64 1
  store i64 1, ptr %ac1
  %ac2 = getelementptr inbounds i64, ptr %aclos, i64 2
  store i64 %statew, ptr %ac2
  %aclosw = ptrtoint ptr %aclos to i64
  %rec = call ptr @tsp_abort_signal_attach(i64 %signal, i64 %aclosw)
  %recw = ptrtoint ptr %rec to i64
  store i64 %recw, ptr %s2
  ret i64 %out
}

define internal i64 @tsp_timer_task_timeout_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %oslot = getelementptr inbounds i64, ptr %env, i64 2
  %out = load i64, ptr %oslot
  %err = call i64 @tsp_error_new(ptr @.tsp_timer_timeout_err_str, i64 0)
  call void @tsp_settle_reject(i64 %out, i64 %err)
  ret i64 0
}

define internal i64 @tsp_timer_task_resolve_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %oslot = getelementptr inbounds i64, ptr %env, i64 2
  %out = load i64, ptr %oslot
  %tslot = getelementptr inbounds i64, ptr %env, i64 3
  %timer = load i64, ptr %tslot
  call void @tsp_timer_dispose(i64 %timer)
  %val = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  call void @tsp_settle_resolve(i64 %out, i64 %val)
  ret i64 0
}

define internal i64 @tsp_timer_task_reject_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %oslot = getelementptr inbounds i64, ptr %env, i64 2
  %out = load i64, ptr %oslot
  %tslot = getelementptr inbounds i64, ptr %env, i64 3
  %timer = load i64, ptr %tslot
  call void @tsp_timer_dispose(i64 %timer)
  %reason = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  call void @tsp_settle_reject(i64 %out, i64 %reason)
  ret i64 0
}

define internal i64 @tsp_timer_timeout(i64 %ms, i64 %second) {
entry:
  %neg = icmp slt i64 %ms, 0
  br i1 %neg, label %trap, label %dispatch
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_timeout_str)
  unreachable
dispatch:
  %isp = call i64 @tsp_is_promise(i64 %second)
  %is_promise = icmp ne i64 %isp, 0
  br i1 %is_promise, label %race, label %callback
callback:
  %timer = call i64 @tsp_timer_new(i64 %ms, i64 %second)
  ret i64 %timer
race:
  %out = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %tclos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_task_timeout_thunk, ptr %tclos
  %tc1 = getelementptr inbounds i64, ptr %tclos, i64 1
  store i64 1, ptr %tc1
  %tc2 = getelementptr inbounds i64, ptr %tclos, i64 2
  store i64 %out, ptr %tc2
  %tclosw = ptrtoint ptr %tclos to i64
  %timer2 = call i64 @tsp_timer_new(i64 %ms, i64 %tclosw)
  %rclos = call ptr @tsp_alloc(i64 32)
  store ptr @tsp_timer_task_resolve_thunk, ptr %rclos
  %rc1 = getelementptr inbounds i64, ptr %rclos, i64 1
  store i64 1, ptr %rc1
  %rc2 = getelementptr inbounds i64, ptr %rclos, i64 2
  store i64 %out, ptr %rc2
  %rc3 = getelementptr inbounds i64, ptr %rclos, i64 3
  store i64 %timer2, ptr %rc3
  %rclosw = ptrtoint ptr %rclos to i64
  %jclos = call ptr @tsp_alloc(i64 32)
  store ptr @tsp_timer_task_reject_thunk, ptr %jclos
  %jc1 = getelementptr inbounds i64, ptr %jclos, i64 1
  store i64 1, ptr %jc1
  %jc2 = getelementptr inbounds i64, ptr %jclos, i64 2
  store i64 %out, ptr %jc2
  %jc3 = getelementptr inbounds i64, ptr %jclos, i64 3
  store i64 %timer2, ptr %jc3
  %jclosw = ptrtoint ptr %jclos to i64
  %child = call i64 @tsp_promise_then(i64 %second, i64 %rclosw, i64 %jclosw)
  ret i64 %out
}

define internal void @tsp_timer_interval_cleanup(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %hslot = getelementptr inbounds i64, ptr %p, i64 5
  %handle = load i64, ptr %hslot
  %has_h = icmp ne i64 %handle, 0
  br i1 %has_h, label %clear_h, label %check_reg
clear_h:
  call void @tsp_clear_timeout(i64 %handle)
  store i64 0, ptr %hslot
  br label %check_reg
check_reg:
  %rslot = getelementptr inbounds i64, ptr %p, i64 7
  %regw = load i64, ptr %rslot
  %has_r = icmp ne i64 %regw, 0
  br i1 %has_r, label %deact, label %done
deact:
  %regp = inttoptr i64 %regw to ptr
  %aslot = getelementptr inbounds i64, ptr %regp, i64 2
  store i64 0, ptr %aslot
  store i64 0, ptr %rslot
  br label %done
done:
  ret void
}

define internal void @tsp_timer_interval_reject_waiters(i64 %word, i64 %err) {
entry:
  %p = inttoptr i64 %word to ptr
  %hslot = getelementptr inbounds i64, ptr %p, i64 8
  %tslot = getelementptr inbounds i64, ptr %p, i64 9
  %head = load ptr, ptr %hslot
  store ptr null, ptr %hslot
  store ptr null, ptr %tslot
  br label %loop
loop:
  %cur = phi ptr [ %head, %entry ], [ %nextp, %advance ]
  %isend = icmp eq ptr %cur, null
  br i1 %isend, label %done, label %body
body:
  %nextp = load ptr, ptr %cur
  %pwslot = getelementptr inbounds i64, ptr %cur, i64 1
  %pword = load i64, ptr %pwslot
  call void @tsp_settle_reject(i64 %pword, i64 %err)
  br label %advance
advance:
  br label %loop
done:
  ret void
}

define internal void @tsp_timer_interval_resolve_waiters(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %hslot = getelementptr inbounds i64, ptr %p, i64 8
  %tslot = getelementptr inbounds i64, ptr %p, i64 9
  %head = load ptr, ptr %hslot
  store ptr null, ptr %hslot
  store ptr null, ptr %tslot
  br label %loop
loop:
  %cur = phi ptr [ %head, %entry ], [ %nextp, %advance ]
  %isend = icmp eq ptr %cur, null
  br i1 %isend, label %done, label %body
body:
  %nextp = load ptr, ptr %cur
  %pwslot = getelementptr inbounds i64, ptr %cur, i64 1
  %pword = load i64, ptr %pwslot
  %done_res = call i64 @tsp_iterator_step_done()
  call void @tsp_settle_resolve(i64 %pword, i64 %done_res)
  br label %advance
advance:
  br label %loop
done:
  ret void
}

define internal i64 @tsp_timer_interval_abort_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %wslot = getelementptr inbounds i64, ptr %env, i64 2
  %word = load i64, ptr %wslot
  %p = inttoptr i64 %word to ptr
  %dslot = getelementptr inbounds i64, ptr %p, i64 4
  %disp = load i64, ptr %dslot
  %already = icmp ne i64 %disp, 0
  br i1 %already, label %ret_zero, label %first
first:
  store i64 1, ptr %dslot
  call void @tsp_timer_interval_cleanup(i64 %word)
  %reason = call i64 @tsp_argv_get(i64 %argc, ptr %argv, i64 0)
  %err = call i64 @tsp_timer_abort_error(i64 %reason)
  call void @tsp_timer_interval_reject_waiters(i64 %word, i64 %err)
  ret i64 0
ret_zero:
  ret i64 0
}

define internal void @tsp_timer_interval_schedule(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %dslot = getelementptr inbounds i64, ptr %p, i64 4
  %disp = load i64, ptr %dslot
  %is_disp = icmp ne i64 %disp, 0
  br i1 %is_disp, label %done, label %clear_old_check
clear_old_check:
  %hslot = getelementptr inbounds i64, ptr %p, i64 5
  %old = load i64, ptr %hslot
  %has_old = icmp ne i64 %old, 0
  br i1 %has_old, label %clear_old, label %make
clear_old:
  call void @tsp_clear_timeout(i64 %old)
  store i64 0, ptr %hslot
  br label %make
make:
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_interval_tick_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %word, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %d2 = getelementptr inbounds i64, ptr %p, i64 2
  %delay = load i64, ptr %d2
  %handle = call i64 @tsp_set_timeout(i64 %closw, i64 %delay, i64 0)
  store i64 %handle, ptr %hslot
  ret void
done:
  ret void
}

define internal i64 @tsp_timer_interval_tick_thunk(ptr %env, i64 %argc, ptr %argv) {
entry:
  %wslot = getelementptr inbounds i64, ptr %env, i64 2
  %word = load i64, ptr %wslot
  %p = inttoptr i64 %word to ptr
  %hslot = getelementptr inbounds i64, ptr %p, i64 5
  store i64 0, ptr %hslot
  %dslot = getelementptr inbounds i64, ptr %p, i64 4
  %disp = load i64, ptr %dslot
  %is_disp = icmp ne i64 %disp, 0
  br i1 %is_disp, label %ret_zero, label %check_signal
check_signal:
  %sslot = getelementptr inbounds i64, ptr %p, i64 3
  %signal = load i64, ptr %sslot
  %no_sig = icmp eq i64 %signal, 0
  br i1 %no_sig, label %check_waiter, label %check_aborted
check_aborted:
  %ab = call i64 @tsp_abort_signal_aborted(i64 %signal)
  %is_ab = icmp ne i64 %ab, 0
  br i1 %is_ab, label %aborted, label %check_waiter
aborted:
  store i64 1, ptr %dslot
  call void @tsp_timer_interval_cleanup(i64 %word)
  %reason = call i64 @tsp_abort_signal_reason(i64 %signal)
  %err = call i64 @tsp_timer_abort_error(i64 %reason)
  call void @tsp_timer_interval_reject_waiters(i64 %word, i64 %err)
  ret i64 0
check_waiter:
  %headslot = getelementptr inbounds i64, ptr %p, i64 8
  %headp = load ptr, ptr %headslot
  %no_waiter = icmp eq ptr %headp, null
  br i1 %no_waiter, label %ret_zero, label %yield
yield:
  %nextp = load ptr, ptr %headp
  store ptr %nextp, ptr %headslot
  %no_next = icmp eq ptr %nextp, null
  br i1 %no_next, label %clear_tail, label %resolve
clear_tail:
  %tailslot = getelementptr inbounds i64, ptr %p, i64 9
  store ptr null, ptr %tailslot
  br label %resolve
resolve:
  %pwslot = getelementptr inbounds i64, ptr %headp, i64 1
  %pword = load i64, ptr %pwslot
  %tickp = getelementptr inbounds i64, ptr %p, i64 6
  %tick = load i64, ptr %tickp
  %ntick = add i64 %tick, 1
  store i64 %ntick, ptr %tickp
  %res = call i64 @tsp_iterator_step_yield(i64 %tick)
  call void @tsp_settle_resolve(i64 %pword, i64 %res)
  ret i64 0
ret_zero:
  ret i64 0
}

define internal i64 @tsp_timer_interval_new(i64 %ms, i64 %signal, i64 %class_id, ptr %vtable) {
entry:
  %neg = icmp slt i64 %ms, 0
  br i1 %neg, label %trap, label %make
trap:
  call void @tsp_trap(ptr @.tsp_trap_negative_timeout_str)
  unreachable
make:
  %p = call ptr @tsp_alloc(i64 80)
  call void @llvm.memset.p0.i64(ptr %p, i8 0, i64 80, i1 false)
  store i64 %class_id, ptr %p
  %vtf = getelementptr inbounds i64, ptr %p, i64 1
  %vtw = ptrtoint ptr %vtable to i64
  store i64 %vtw, ptr %vtf
  %dslot = getelementptr inbounds i64, ptr %p, i64 2
  store i64 %ms, ptr %dslot
  %sslot = getelementptr inbounds i64, ptr %p, i64 3
  store i64 %signal, ptr %sslot
  %word = ptrtoint ptr %p to i64
  %no_sig = icmp eq i64 %signal, 0
  br i1 %no_sig, label %done, label %with_signal
with_signal:
  %ab = call i64 @tsp_abort_signal_aborted(i64 %signal)
  %is_ab = icmp ne i64 %ab, 0
  br i1 %is_ab, label %pre_aborted, label %attach
pre_aborted:
  %disp0 = getelementptr inbounds i64, ptr %p, i64 4
  store i64 1, ptr %disp0
  ret i64 %word
attach:
  %clos = call ptr @tsp_alloc(i64 24)
  store ptr @tsp_timer_interval_abort_thunk, ptr %clos
  %c1 = getelementptr inbounds i64, ptr %clos, i64 1
  store i64 1, ptr %c1
  %c2 = getelementptr inbounds i64, ptr %clos, i64 2
  store i64 %word, ptr %c2
  %closw = ptrtoint ptr %clos to i64
  %rec = call ptr @tsp_abort_signal_attach(i64 %signal, i64 %closw)
  %recw = ptrtoint ptr %rec to i64
  %rslot = getelementptr inbounds i64, ptr %p, i64 7
  store i64 %recw, ptr %rslot
  ret i64 %word
done:
  ret i64 %word
}

define internal i64 @tsp_timer_interval_next(i64 %word) {
entry:
  %p = inttoptr i64 %word to ptr
  %sslot = getelementptr inbounds i64, ptr %p, i64 3
  %signal = load i64, ptr %sslot
  %no_sig = icmp eq i64 %signal, 0
  br i1 %no_sig, label %check_disposed, label %check_aborted
check_aborted:
  %ab = call i64 @tsp_abort_signal_aborted(i64 %signal)
  %is_ab = icmp ne i64 %ab, 0
  br i1 %is_ab, label %aborted, label %check_disposed
aborted:
  %dslot = getelementptr inbounds i64, ptr %p, i64 4
  store i64 1, ptr %dslot
  call void @tsp_timer_interval_cleanup(i64 %word)
  %reason = call i64 @tsp_abort_signal_reason(i64 %signal)
  %err = call i64 @tsp_timer_abort_error(i64 %reason)
  %rej = call i64 @tsp_promise_reject(i64 %err)
  ret i64 %rej
check_disposed:
  %d2 = getelementptr inbounds i64, ptr %p, i64 4
  %disp = load i64, ptr %d2
  %is_disp = icmp ne i64 %disp, 0
  br i1 %is_disp, label %done, label %wait
done:
  %dres = call i64 @tsp_iterator_step_done()
  %dpro = call i64 @tsp_promise_resolve(i64 %dres)
  ret i64 %dpro
wait:
  %prom = call i64 @tsp_promise_alloc(i64 0, i64 0)
  %waiter = call ptr @tsp_alloc(i64 16)
  store ptr null, ptr %waiter
  %ws = getelementptr inbounds i64, ptr %waiter, i64 1
  store i64 %prom, ptr %ws
  %hslot = getelementptr inbounds i64, ptr %p, i64 8
  %tslot = getelementptr inbounds i64, ptr %p, i64 9
  %tail = load ptr, ptr %tslot
  %empty = icmp eq ptr %tail, null
  br i1 %empty, label %first, label %append
first:
  store ptr %waiter, ptr %hslot
  store ptr %waiter, ptr %tslot
  br label %maybe_schedule
append:
  store ptr %waiter, ptr %tail
  store ptr %waiter, ptr %tslot
  br label %maybe_schedule
maybe_schedule:
  %hs = getelementptr inbounds i64, ptr %p, i64 5
  %handle = load i64, ptr %hs
  %has_h = icmp ne i64 %handle, 0
  br i1 %has_h, label %ret_prom, label %schedule
schedule:
  call void @tsp_timer_interval_schedule(i64 %word)
  br label %ret_prom
ret_prom:
  ret i64 %prom
}

define internal i64 @tsp_timer_interval_dispose(i64 %word) {
entry:
  %is_zero = icmp eq i64 %word, 0
  br i1 %is_zero, label %ret_zero, label %check
check:
  %p = inttoptr i64 %word to ptr
  %dslot = getelementptr inbounds i64, ptr %p, i64 4
  %disp = load i64, ptr %dslot
  %already = icmp ne i64 %disp, 0
  br i1 %already, label %ret_zero, label %do_dispose
do_dispose:
  store i64 1, ptr %dslot
  call void @tsp_timer_interval_cleanup(i64 %word)
  call void @tsp_timer_interval_resolve_waiters(i64 %word)
  ret i64 0
ret_zero:
  ret i64 0
}

define internal void @tsp_dispose(i64 %word) {
entry:
  %is_zero = icmp eq i64 %word, 0
  br i1 %is_zero, label %done, label %check
check:
  %p = inttoptr i64 %word to ptr
  %tag = load i64, ptr %p
  %is_ctrl = icmp eq i64 %tag, -9000000000000000001
  br i1 %is_ctrl, label %ctrl, label %check_disp
ctrl:
  call void @tsp_abort_controller_abort(i64 %word, i64 0)
  ret void
check_disp:
  %is_disp = icmp eq i64 %tag, -9000000000000000002
  br i1 %is_disp, label %disp, label %check_timer
disp:
  %es = getelementptr inbounds i64, ptr %p, i64 2
  %ew = load i64, ptr %es
  %enull = icmp eq i64 %ew, 0
  br i1 %enull, label %done, label %deactivate
deactivate:
  %ep = inttoptr i64 %ew to ptr
  %as = getelementptr inbounds i64, ptr %ep, i64 2
  store i64 0, ptr %as
  ret void
check_timer:
  %is_timer = icmp eq i64 %tag, -9000000000000000003
  br i1 %is_timer, label %timer, label %done
timer:
  call void @tsp_timer_dispose(i64 %word)
  ret void
done:
  ret void
}
"#;
