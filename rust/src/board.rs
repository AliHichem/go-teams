//! Groups agents into kanban lanes by their live state.

use crate::model::Agent;
use crate::status::State;

/// Lanes are the board columns, left to right. Each lane is one state.
pub const LANES: [State; 3] = [State::Working, State::Waiting, State::Idle];

/// One lane. `agents` holds indices into the slice `columns` was given, in that
/// slice's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub state: State,
    pub agents: Vec<usize>,
}

/// One column per lane, in LANES order.
pub fn columns(agents: &[Agent]) -> Vec<Column> {
    let mut cols: Vec<Column> = LANES
        .iter()
        .map(|&state| Column { state, agents: Vec::new() })
        .collect();
    for (i, a) in agents.iter().enumerate() {
        if let Some(c) = cols.iter_mut().find(|c| c.state == a.state) {
            c.agents.push(i);
        }
    }
    cols
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Session;

    fn agent(state: State) -> Agent {
        Agent {
            key: String::new(),
            pid: 0,
            cwd: String::new(),
            name: String::new(),
            state,
            session: Session::default(),
        }
    }

    #[test]
    fn columns_group_by_state_in_lane_order() {
        let agents = [
            agent(State::Working),
            agent(State::Idle),
            agent(State::Waiting),
            agent(State::Working),
        ];
        let cols = columns(&agents);
        let got: Vec<(State, Vec<usize>)> = cols.into_iter().map(|c| (c.state, c.agents)).collect();
        assert_eq!(
            got,
            vec![
                (State::Working, vec![0, 3]),
                (State::Waiting, vec![2]),
                (State::Idle, vec![1]),
            ]
        );
    }
}
