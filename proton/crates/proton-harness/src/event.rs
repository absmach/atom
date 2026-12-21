//! What is said while an agent works, the same for every agent.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A turn began.
    Started {
        turn: u64,
        agent: String,
    },
    /// The agent's own name for the conversation, to go on with it.
    Conversation {
        id: String,
    },
    Text {
        text: String,
    },
    /// The agent uses a tool; `about` is the file, command or words it is for.
    Tool {
        id: String,
        name: String,
        about: String,
    },
    ToolEnd {
        id: String,
        ok: bool,
        output: String,
    },
    /// It asks, and ends its turn: the answer is the next turn's prompt.
    Question {
        text: String,
    },
    /// What a step took. No agent can be made to say what it costs.
    Usage {
        input: u64,
        output: u64,
        cost: Option<f64>,
    },
    /// Something went wrong that need not end the turn.
    Failure {
        message: String,
    },
    /// A file is not as it was before the turn. Found by comparing, so a
    /// change by a command shows too.
    File {
        path: String,
        change: Change,
    },
    /// The checks begin.
    Checking,
    Checked {
        /// What fails now and did not before the turn.
        problems: Vec<String>,
        /// How many failed before it already, and still do.
        before: usize,
        /// What a person has to agree to.
        held: Vec<String>,
    },
    /// What failed goes back to the agent, for the `round`th time.
    Repair {
        round: u32,
    },
    /// The last word on a turn.
    End {
        outcome: Outcome,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Changed,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It is done, and nothing fails that did not before.
    Done,
    /// Something still fails after the last repair.
    Failing,
    /// The agent itself failed.
    Failed,
    /// It took too long.
    OutOfTime,
    /// A person has to agree to it, or undo it.
    Waiting,
    Stopped,
}
