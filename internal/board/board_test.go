package board

import (
	"reflect"
	"testing"

	"go-teams/internal/model"
	"go-teams/internal/worklog"
)

func TestColumnsByLatestEvent(t *testing.T) {
	evs, _, err := worklog.NewReader("testdata/worklog.jsonl").Next()
	if err != nil {
		t.Fatal(err)
	}
	tasks := model.Build(evs, nil)

	got := make(map[string][]string)
	for _, c := range Columns(tasks) {
		for _, i := range c.Tasks {
			got[c.Name] = append(got[c.Name], tasks[i].ID)
		}
	}
	want := map[string][]string{
		"assigned": {"T-101"},
		"started":  {"T-102", "T-105", "T-106"},
		"blocked":  {"T-103"},
		"done":     {"T-104"},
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
