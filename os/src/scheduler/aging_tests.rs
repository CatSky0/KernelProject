use crate::scheduler::{Mlfq, ReadyReason, SchedulingPolicy};

fn new_policy() -> Mlfq<u8> {
    assert_eq!(Mlfq::<u8>::NAME, "mlfq-aging");
    Mlfq::new(10, 200)
}

fn run(policy: &mut Mlfq<u8>, task: u8, now: usize) {
    assert_eq!(policy.dequeue(now), Some(task));
    policy.start_running(now);
}

fn exhaust(policy: &mut Mlfq<u8>, task: u8, now: usize) {
    policy.account_running(now);
    assert!(policy.on_timer_tick(now));
    policy.enqueue(task, ReadyReason::Preempted, now);
}

fn q1() -> Mlfq<u8> {
    let mut policy = new_policy();
    policy.enqueue(1, ReadyReason::New, 0);
    run(&mut policy, 1, 0);
    exhaust(&mut policy, 1, 10);
    policy
}

#[test]
fn count_first_budget_exhaustion_per_slice() {
    let mut policy = q1();
    assert_eq!(policy.overruns[0], [1, 0, 0]);
    run(&mut policy, 1, 10);
    policy.account_running(25);
    assert_eq!(policy.overruns[1], [0, 0, 0]);
    policy.account_running(34);
    policy.account_running(36);
    assert_eq!(policy.overruns[1], [1, 4, 4]);
    assert_eq!(policy.overruns[2], [0, 0, 0]);
}

#[test]
fn below_threshold_stays_in_q1() {
    let mut policy = q1();
    policy.check_aging(209);
    assert_eq!(policy.ready[1][0].slice.wait.current(209), 199);
    assert!(policy.ready[0].is_empty());
}

#[test]
fn exact_and_over_threshold_promote_with_continuous_wait() {
    for now in [210, 213] {
        let mut policy = q1();
        run(&mut policy, 1, now);
        let slice = policy.running.as_ref().unwrap();
        assert_eq!(
            (slice.level, slice.remaining, slice.wait.promotions),
            (0, 10, 1)
        );
        assert_eq!(
            (
                slice.wait.total,
                slice.wait.maximum,
                slice.wait.current(now)
            ),
            (now - 10, now - 10, 0)
        );
        assert_eq!(slice.wait.cpu, 10);
    }
}

#[test]
fn original_q0_then_q2_and_q1_preserve_queue_order_without_duplicates() {
    let mut policy = q1();
    run(&mut policy, 1, 10);
    exhaust(&mut policy, 1, 30);
    for (task, start) in [(2, 31), (3, 42)] {
        policy.enqueue(task, ReadyReason::New, start);
        run(&mut policy, task, start);
        exhaust(&mut policy, task, start + 10);
    }
    policy.enqueue(4, ReadyReason::New, 250);
    for task in [4, 1, 2, 3] {
        run(&mut policy, task, 260);
        policy.on_exit();
    }
    assert_eq!(policy.dequeue(280), None);
}

#[test]
fn q0_checks_do_not_refill_partially_used_runtime_budget() {
    let mut policy = new_policy();
    policy.enqueue(1, ReadyReason::New, 0);
    run(&mut policy, 1, 0);
    policy.account_running(4);
    policy.enqueue(1, ReadyReason::Yielded, 4);
    policy.check_aging(250);
    run(&mut policy, 1, 500);
    policy.account_running(505);
    assert!(!policy.on_timer_tick(505));
    policy.account_running(506);
    assert!(policy.on_timer_tick(506));
}

#[test]
fn running_and_multiple_queue_residences_are_disjoint() {
    let mut policy = new_policy();
    policy.enqueue(1, ReadyReason::New, 1);
    run(&mut policy, 1, 20);
    policy.account_running(25);
    policy.enqueue(1, ReadyReason::Yielded, 25);
    run(&mut policy, 1, 32);
    policy.account_running(35);
    let wait = &policy.running.as_ref().unwrap().wait;
    assert_eq!(
        (wait.total, wait.maximum, wait.current(35), wait.cpu),
        (26, 19, 0, 8)
    );
}

#[test]
fn blocked_interval_between_ready_episodes_is_excluded() {
    // The kernel currently polls. Exercise ready membership independently of
    // whether the gap is spent running or blocked.
    let mut wait = super::ReadyTime::default();
    wait.enter(10);
    assert_eq!(wait.leave(25), 15);
    assert_eq!(wait.current(2_000), 0);
    wait.enter(2_000);
    assert_eq!(wait.leave(2_007), 7);
    assert_eq!((wait.total, wait.maximum), (22, 15));
}

#[test]
fn aging_checks_during_ticks_with_a_continuously_running_task() {
    let mut policy = q1();
    policy.enqueue(2, ReadyReason::New, 11);
    run(&mut policy, 2, 11);
    policy.account_running(211);
    assert!(policy.on_timer_tick(211));
    assert_eq!(policy.ready[0][0].task, 1);
    policy.on_exit();
    run(&mut policy, 1, 211);
    policy.on_exit();
    policy.check_aging(500);
    assert_eq!(policy.dequeue(500), None);
}

#[test]
fn converts_fractional_clock_units_and_handles_counter_wrap() {
    let convert = super::super::milliseconds_to_units;
    assert_eq!(convert(200, 10_000_000), Some(2_000_000));
    assert_eq!(convert(1, 1001), Some(2));
    assert_eq!(convert(0, 10_000_000), None);
    assert_eq!(convert(usize::MAX, usize::MAX), None);
    let mut wait = super::ReadyTime::default();
    wait.enter(usize::MAX - 4);
    assert_eq!(wait.leave(5), 10);
}

fn budget(level: usize, remaining: usize) -> super::TimeSlice {
    let mut slice = super::TimeSlice::new(remaining);
    slice.level = level;
    slice
}

#[test]
fn wait_wake_switch_changes_only_one_q1_selection_and_preserves_budget() {
    for enabled in [false, true] {
        let mut policy = q1().with_wait_wake_priority(enabled);
        policy.on_wake(2, budget(1, 7), 11, true);
        policy.enqueue(3, ReadyReason::New, 11);
        run(&mut policy, 3, 11);
        policy.on_exit();
        if !enabled {
            run(&mut policy, 1, 12);
            policy.on_exit();
        }
        run(&mut policy, 2, 13);
        let slice = policy.running.as_ref().unwrap();
        assert_eq!(
            (slice.level, slice.remaining, slice.wait_wake_pending),
            (1, 7, false)
        );
        policy.account_running(15);
        policy.enqueue(2, ReadyReason::Yielded, 15);
        if enabled {
            run(&mut policy, 1, 15);
            policy.on_exit();
        }
        run(&mut policy, 2, 16);
        assert_eq!(policy.running.as_ref().unwrap().remaining, 5);
    }
}

#[test]
fn consecutive_wakes_cannot_stack_or_skip_ordinary_q1() {
    let mut policy = q1().with_wait_wake_priority(true);
    policy.on_wake(2, budget(1, 7), 11, true);
    policy.on_wake(3, budget(1, 6), 12, true);
    assert!(!policy.ready[1][2].slice.wait_wake_pending);
    run(&mut policy, 2, 13);
    assert!(policy.q1_ordinary_due);
    policy.account_running(14);
    let blocked = policy.on_block();
    policy.on_wake(2, blocked, 15, true);
    assert!(!policy.ready[1][2].slice.wait_wake_pending);
    policy.enqueue(4, ReadyReason::New, 16);
    run(&mut policy, 4, 16);
    policy.on_exit();
    assert!(policy.q1_ordinary_due);
    run(&mut policy, 1, 17);
    policy.on_exit();
    assert!(!policy.q1_ordinary_due);
    policy.on_wake(5, budget(1, 5), 18, true);
    run(&mut policy, 5, 18);
    policy.on_exit();
    for task in [3, 2] {
        run(&mut policy, task, 19);
        policy.on_exit();
    }
    assert!(policy.dequeue(20).is_none());
}

#[test]
fn exhausted_unrelated_or_other_levels_do_not_qualify() {
    let mut policy = q1().with_wait_wake_priority(true);
    for (task, level, remaining, child_exited) in [
        (2, 0, 0, true),
        (3, 1, 0, true),
        (4, 1, 6, false),
        (5, 2, 6, true),
    ] {
        policy.on_wake(task, budget(level, remaining), 11, child_exited);
    }
    assert!(
        policy
            .ready
            .iter()
            .flatten()
            .all(|entry| !entry.slice.wait_wake_pending)
    );
    assert_eq!(policy.ready[1][1].slice.remaining, 20);
    assert_eq!(policy.ready[2][0].slice.remaining, 40);
    for task in [1, 2, 4, 3, 5] {
        run(&mut policy, task, 12);
        policy.on_exit();
    }
}

#[test]
fn aging_cancels_credit_and_empty_q1_does_not_create_it() {
    let mut policy = q1().with_wait_wake_priority(true);
    policy.on_wake(2, budget(1, 6), 10, true);
    assert!(policy.ready[1][1].slice.wait_wake_pending);
    policy.check_aging(220);
    assert!(
        policy.ready[0]
            .iter()
            .all(|entry| !entry.slice.wait_wake_pending)
    );
    for task in [1, 2] {
        run(&mut policy, task, 220);
        policy.on_exit();
    }
    policy.on_wake(3, budget(1, 8), 225, true);
    assert!(!policy.ready[1][0].slice.wait_wake_pending);
}

#[test]
fn q0_wake_priority_uses_the_normal_demoted_budget_and_fifo_debt() {
    for enabled in [false, true] {
        let mut policy = q1().with_q0_demotion_priority(enabled);
        policy.on_wake(2, budget(0, 0), 11, true);
        let slice = &policy.ready[1][1].slice;
        assert_eq!(
            (slice.level, slice.remaining, slice.wait_wake_pending),
            (1, 20, enabled)
        );
        if enabled {
            run(&mut policy, 2, 12);
            assert!(policy.q1_ordinary_due);
            policy.on_exit();
            policy.on_wake(3, budget(0, 0), 13, true);
            assert!(!policy.ready[1][1].slice.wait_wake_pending);
        }
        run(&mut policy, 1, 14);
        policy.on_exit();
        run(&mut policy, if enabled { 3 } else { 2 }, 15);
        assert_eq!(policy.running.as_ref().unwrap().remaining, 20);
    }
}

#[test]
fn q0_wake_priority_excludes_other_transitions() {
    let mut policy = q1().with_q0_demotion_priority(true);
    policy.on_wake(2, budget(0, 3), 11, true);
    policy.on_wake(3, budget(1, 6), 11, true);
    policy.on_wake(4, budget(0, 0), 11, false);
    policy.on_wake(5, budget(1, 0), 11, true);
    run(&mut policy, 2, 12);
    policy.account_running(15);
    policy.enqueue(2, ReadyReason::Yielded, 15);
    assert!(
        policy
            .ready
            .iter()
            .flatten()
            .all(|entry| !entry.slice.wait_wake_pending)
    );
    for task in [1, 3, 4, 2, 5] {
        run(&mut policy, task, 16);
        policy.on_exit();
    }
}
