// Package board groups agents into kanban lanes by their live state.
package board

import (
	"go-teams/internal/model"
	"go-teams/internal/status"
)

// Lanes are the board columns, left to right. Each lane is one status.State.
var Lanes = []string{string(status.Working), string(status.Waiting), string(status.Idle)}

// Column is one lane. Agents holds indices into the slice Columns was given, in
// that slice's order.
type Column struct {
	Name   string
	Agents []int
}

// Columns returns one column per lane, in Lanes order.
func Columns(agents []model.Agent) []Column {
	cols := make([]Column, len(Lanes))
	for i, name := range Lanes {
		cols[i].Name = name
	}
	for i, a := range agents {
		for c := range cols {
			if cols[c].Name == string(a.State) {
				cols[c].Agents = append(cols[c].Agents, i)
				break
			}
		}
	}
	return cols
}
