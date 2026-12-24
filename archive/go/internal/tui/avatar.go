package tui

import (
	"bytes"
	"embed"
	"image"
	"image/color"
	"image/png"
	"math"
	"strconv"
	"strings"

	tea "charm.land/bubbletea/v2"
)

// Picture sizes in cells. An agent's card shows the large picture; chat bubbles
// and kanban cards show the same pictures at the small size.
const (
	avatarCols     = 4
	avatarRows     = 2
	miniAvatarCols = 2
	miniAvatarRows = 1
)

// avatarFS holds the DiceBear critters PNGs, one per worktree dir name (base of
// cwd). See avatars/README.md.
//
//go:embed avatars/*.png
var avatarFS embed.FS

// avatarPics is each named picture with rounded corners, decoded once at start-up.
var avatarPics = map[string]image.Image{}

// avatarSlot is where an agent's picture goes in a pane's content: x, y in
// cells from the content's top left, cols x rows cells.
type avatarSlot struct {
	name       string
	x, y       int
	cols, rows int
}

// placeAvatars returns the pictures for a pane whose outer box is w x h cells at
// (x0, y0). A picture that does not fit inside the pane's border is dropped.
// gen is the terminal resize generation. Bubble Tea's renderer drops Kitty
// images on resize, so each generation gets new keys and the pictures are
// uploaded again.
func placeAvatars(slots []avatarSlot, x0, y0, w, h, gen int) []tea.Image {
	imgs := make([]tea.Image, 0, len(slots))
	for _, s := range slots {
		img, ok := avatarPics[s.name]
		if !ok || s.x < 0 || s.y < 0 || s.x+s.cols > w-2 || s.y+s.rows > h-2 {
			continue
		}
		key := s.name + "#" + strconv.Itoa(gen)
		imgs = append(imgs, tea.Image{Image: img, Key: key, X: x0 + 1 + s.x, Y: y0 + 1 + s.y, Width: s.cols, Height: s.rows})
	}
	return imgs
}

func init() {
	files, err := avatarFS.ReadDir("avatars")
	if err != nil {
		panic(err)
	}
	for _, f := range files {
		data, err := avatarFS.ReadFile("avatars/" + f.Name())
		if err != nil {
			panic(err)
		}
		src, err := png.Decode(bytes.NewReader(data))
		if err != nil {
			panic(err)
		}
		avatarPics[strings.TrimSuffix(f.Name(), ".png")] = roundCorners(src)
	}
}

// roundCorners returns src with its corners made transparent, so each picture
// reads as a rounded tile. The radius is a quarter of the shorter side.
func roundCorners(src image.Image) image.Image {
	b := src.Bounds()
	w, h := float64(b.Dx()), float64(b.Dy())
	r := min(w, h) / 4
	dst := image.NewNRGBA(b)
	for y := b.Min.Y; y < b.Max.Y; y++ {
		for x := b.Min.X; x < b.Max.X; x++ {
			c := color.NRGBAModel.Convert(src.At(x, y)).(color.NRGBA)
			if !insideRounded(float64(x-b.Min.X)+0.5, float64(y-b.Min.Y)+0.5, w, h, r) {
				c.A = 0
			}
			dst.SetNRGBA(x, y, c)
		}
	}
	return dst
}

// insideRounded reports whether (x, y) lies inside a w x h rectangle with corners
// of radius r.
func insideRounded(x, y, w, h, r float64) bool {
	cx := math.Max(r, math.Min(x, w-r))
	cy := math.Max(r, math.Min(y, h-r))
	dx, dy := x-cx, y-cy
	return dx*dx+dy*dy <= r*r
}
