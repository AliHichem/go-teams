// Package board groups tasks into state lanes for the kanban view.
package board

import "go-teams/internal/model"

// Lanes are the board columns, left to right. A task sits in the lane of its
// latest event, so a task that was blocked and started again is in started.
var Lanes = []string{"assigned", "started", "blocked", "done"}

// Column is one lane. Tasks holds indices into the slice Columns was given, in
// that slice's order.
type Column struct {
	Name  string
	Tasks []int
}

// Columns returns one column per lane, in Lanes order.
func Columns(tasks []*model.Task) []Column {
	cols := make([]Column, len(Lanes))
	for i, name := range Lanes {
		cols[i].Name = name
	}
	for i, t := range tasks {
		for c := range cols {
			if cols[c].Name == t.State {
				cols[c].Tasks = append(cols[c].Tasks, i)
				break
			}
		}
	}
	return cols
}
