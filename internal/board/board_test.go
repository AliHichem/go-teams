package board

import (
	"reflect"
	"testing"

	"go-teams/internal/model"
	"go-teams/internal/status"
)

func TestColumnsGroupByState(t *testing.T) {
	agents := []model.Agent{
		{Name: "a", State: status.Working},
		{Name: "b", State: status.Idle},
		{Name: "c", State: status.Waiting},
		{Name: "d", State: status.Working},
	}
	got := make(map[string][]int)
	for _, c := range Columns(agents) {
		got[c.Name] = c.Agents
	}
	want := map[string][]int{
		"working": {0, 3},
		"waiting": {2},
		"idle":    {1},
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("columns = %v, want %v", got, want)
	}
}

func TestColumnsOrderFollowsLanes(t *testing.T) {
	cols := Columns(nil)
	if len(cols) != len(Lanes) {
		t.Fatalf("got %d columns, want %d", len(cols), len(Lanes))
	}
	for i, c := range cols {
		if c.Name != Lanes[i] {
			t.Errorf("column %d = %s, want %s", i, c.Name, Lanes[i])
		}
	}
}
