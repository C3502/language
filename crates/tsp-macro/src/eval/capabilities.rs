//! Capability profiles for the unified Core IR evaluator.
//!
//! Input: optional explicit profile selection by the host compiler phase.
//! Output: step/depth budgets and feature permissions checked by `exec`.
//!
//! The same evaluator runs constant folding, compile-time evaluation, and
//! macro execution; only this permission profile differs between them.

/// Permissions and resource budgets for one evaluation run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvalCapabilities {
    /// Whether loops and recursion through `Loop` statements are permitted.
    pub allow_loops: bool,
    /// Whether assignments and mutating operations are permitted.
    pub allow_mutation: bool,
    /// Whether standard I/O and process effects are permitted.
    pub allow_io: bool,
    /// Whether `await` and asynchronous execution are permitted.
    pub allow_async: bool,
    /// Whether reading the system clock (`Date.now`) is permitted.
    pub allow_time: bool,
    /// Maximum number of evaluator steps before `StepLimitExceeded`.
    pub max_steps: u64,
    /// Maximum nested call depth before `DepthLimitExceeded`.
    pub max_call_depth: u32,
}

impl EvalCapabilities {
    /// Profile for pure constant evaluation: no loops, mutation, I/O, or
    /// asynchronous execution.
    pub fn constant_only() -> Self {
        Self {
            allow_loops: false,
            allow_mutation: false,
            allow_io: false,
            allow_async: false,
            allow_time: false,
            max_steps: 100_000,
            max_call_depth: 256,
        }
    }

    /// Profile for compile-time evaluation of pure computations: loops and
    /// local/global mutation are allowed, but external I/O and async are not.
    pub fn compile_time() -> Self {
        Self {
            allow_loops: true,
            allow_mutation: true,
            allow_io: false,
            allow_async: false,
            allow_time: false,
            max_steps: 1_000_000,
            max_call_depth: 512,
        }
    }

    /// Profile for macro runtime execution: everything is allowed with larger
    /// step and call-depth budgets.
    pub fn macro_runtime() -> Self {
        Self {
            allow_loops: true,
            allow_mutation: true,
            allow_io: true,
            allow_async: true,
            allow_time: true,
            max_steps: 10_000_000,
            max_call_depth: 1024,
        }
    }

    /// Replaces the step budget, returning the updated profile.
    pub fn with_max_steps(mut self, max_steps: u64) -> Self {
        self.max_steps = max_steps;
        self
    }

    /// Replaces the call-depth budget, returning the updated profile.
    pub fn with_max_call_depth(mut self, max_call_depth: u32) -> Self {
        self.max_call_depth = max_call_depth;
        self
    }
}

impl Default for EvalCapabilities {
    fn default() -> Self {
        Self::macro_runtime()
    }
}
