//! Cross-platform state for the seven-stage Windows setup flow.
//!
//! This module holds no credentials, engine access, files or UI. It only tracks
//! which stage is current and whether the operator may advance. The launcher
//! owns workers, saved records and container state; it records each worker's
//! verdict here so the flow rules stay testable without Windows.

/// The seven stages, in order. Only the current stage is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prerequisites,
    Release,
    Images,
    Device,
    Enrolment,
    Stack,
    Onboarding,
}

const STEPS: [Step; 7] = [Step::Prerequisites, Step::Release, Step::Images, Step::Device, Step::Enrolment, Step::Stack, Step::Onboarding];

impl Step {
    fn at(index: usize) -> Self {
        STEPS[index]
    }

    /// Position of this stage in the ordered flow.
    pub fn index(self) -> usize {
        STEPS.iter().position(|step| *step == self).unwrap_or_default()
    }
}

/// Evidence state for one stage. Only `Passed` unlocks the next stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Idle,
    Running,
    Passed,
    Failed,
    /// Saved state cannot be trusted; recovery is required before any advance.
    Recovery,
}

/// A finished worker's verdict for the current stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepResult {
    Passed,
    Failed,
    Recovery,
}

impl From<StepResult> for Gate {
    fn from(result: StepResult) -> Self {
        match result {
            StepResult::Passed => Gate::Passed,
            StepResult::Failed => Gate::Failed,
            StepResult::Recovery => Gate::Recovery,
        }
    }
}

/// The stage flow. Entering a stage revalidates it; entering `Release` also
/// invalidates every downstream stage so prepared state cannot outlive it.
pub struct Wizard {
    current: Step,
    gates: [Gate; 7],
}

impl Default for Wizard {
    fn default() -> Self {
        Self::new()
    }
}

impl Wizard {
    pub fn new() -> Self {
        Self { current: Step::Prerequisites, gates: [Gate::Idle; 7] }
    }

    pub fn step(&self) -> Step {
        self.current
    }

    pub fn gate(&self, step: Step) -> Gate {
        self.gates[step.index()]
    }

    pub fn current_gate(&self) -> Gate {
        self.gate(self.current)
    }

    /// A worker is running for the current stage.
    pub fn busy(&self) -> bool {
        self.current_gate() == Gate::Running
    }

    pub fn can_go_back(&self) -> bool {
        self.current.index() > 0
    }

    pub fn can_go_next(&self) -> bool {
        self.current.index() + 1 < STEPS.len()
    }

    /// Next unlocks only after the current stage verified a pass and no worker runs.
    pub fn next_enabled(&self, worker_pending: bool) -> bool {
        !worker_pending && !self.busy() && self.current_gate() == Gate::Passed
    }

    /// Mark the current stage's worker as running.
    pub fn begin(&mut self) {
        self.gates[self.current.index()] = Gate::Running;
    }

    /// Finish a worker that cannot supply a stage verdict. The stage must revalidate.
    pub fn finish_unrecorded(&mut self) {
        self.gates[self.current.index()] = Gate::Idle;
    }

    /// Record a finished worker's verdict for the current stage.
    pub fn record(&mut self, result: StepResult) {
        self.gates[self.current.index()] = result.into();
    }

    /// Enter a stage. The stage must run again before it can pass, and entering
    /// `Release` invalidates every downstream stage.
    pub fn enter(&mut self, step: Step) {
        self.current = step;
        let index = step.index();
        if step == Step::Release {
            for gate in &mut self.gates[index..] {
                *gate = Gate::Idle;
            }
        } else {
            self.gates[index] = Gate::Idle;
        }
    }

    /// Advance one stage when the current stage has passed. Does not run a worker.
    pub fn advance(&mut self, worker_pending: bool) -> bool {
        if !self.next_enabled(worker_pending) || !self.can_go_next() {
            return false;
        }
        self.enter(Step::at(self.current.index() + 1));
        true
    }

    /// Return one stage. The target stage is revalidated. Refuses while a worker runs.
    pub fn back(&mut self) -> bool {
        if self.busy() || !self.can_go_back() {
            return false;
        }
        self.enter(Step::at(self.current.index() - 1));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Gate, Step, StepResult, Wizard};

    fn advance_to_onboarding(wizard: &mut Wizard) {
        while wizard.can_go_next() {
            wizard.begin();
            wizard.record(StepResult::Passed);
            assert!(wizard.advance(false), "a passed stage with a next stage should advance");
        }
    }

    #[test]
    fn next_needs_a_verified_pass_and_no_running_worker() {
        let mut wizard = Wizard::new();
        assert!(!wizard.next_enabled(false));
        wizard.begin();
        assert!(wizard.busy());
        assert!(!wizard.next_enabled(false));
        wizard.record(StepResult::Failed);
        assert!(!wizard.next_enabled(false));
        wizard.begin();
        wizard.record(StepResult::Recovery);
        assert_eq!(wizard.current_gate(), Gate::Recovery);
        assert!(!wizard.next_enabled(false));
        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(wizard.next_enabled(false));
        assert!(wizard.advance(false));
        assert_eq!(wizard.step(), Step::Release);
    }

    #[test]
    fn unrecorded_worker_cannot_preserve_a_pass_or_advance_while_pending() {
        let mut wizard = Wizard::new();
        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(!wizard.next_enabled(true));
        assert!(!wizard.advance(true));
        assert_eq!(wizard.step(), Step::Prerequisites);

        wizard.begin();
        assert!(!wizard.next_enabled(false));
        wizard.finish_unrecorded();
        assert_eq!(wizard.current_gate(), Gate::Idle);
        assert!(!wizard.next_enabled(false));
        assert!(!wizard.advance(false));

        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(wizard.next_enabled(false));
    }

    #[test]
    fn entering_release_invalidates_every_downstream_stage() {
        let mut wizard = Wizard::new();
        advance_to_onboarding(&mut wizard);
        assert_eq!(wizard.step(), Step::Onboarding);
        wizard.enter(Step::Release);
        assert_eq!(wizard.step(), Step::Release);
        for step in [Step::Release, Step::Images, Step::Device, Step::Enrolment, Step::Stack, Step::Onboarding] {
            assert_eq!(wizard.gate(step), Gate::Idle, "{step:?} should be invalidated by a new release");
        }
        assert_eq!(wizard.gate(Step::Prerequisites), Gate::Passed);
    }

    #[test]
    fn returning_to_a_stage_revalidates_it() {
        let mut wizard = Wizard::new();
        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(wizard.advance(false));
        assert_eq!(wizard.current_gate(), Gate::Idle);
        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(wizard.back());
        assert_eq!(wizard.step(), Step::Prerequisites);
        assert_eq!(wizard.current_gate(), Gate::Idle);
        assert!(!wizard.next_enabled(false));
    }

    #[test]
    fn navigation_refuses_while_a_worker_runs() {
        let mut wizard = Wizard::new();
        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(wizard.advance(false));
        wizard.begin();
        assert!(wizard.busy());
        assert!(!wizard.back());
        assert!(!wizard.advance(false));
        assert_eq!(wizard.step(), Step::Release);
    }

    #[test]
    fn cannot_advance_past_the_last_stage() {
        let mut wizard = Wizard::new();
        advance_to_onboarding(&mut wizard);
        assert!(!wizard.can_go_next());
        wizard.begin();
        wizard.record(StepResult::Passed);
        assert!(!wizard.advance(false));
        assert_eq!(wizard.step(), Step::Onboarding);
    }
}
