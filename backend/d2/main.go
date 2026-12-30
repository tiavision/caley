// caley-d2 draws one D2 diagram with the official D2 library: a small program of its own beside the server, which
// starts it once per drawing (src/diagrams.rs), so whatever a diagram's text does to it, the server only sees a program
// that ended. It reads {"text", "dark"} from stdin and writes {"svg"} or {"mistake", "line"} (line 0: no one line).
//
// All of D2's layout engines are in it: Dagre, its default, and ELK and TALA for a text that asks for one
// (`vars: {d2-config: {layout-engine: elk}}`; `layout: cycle` and the like bring TALA by themselves). Nothing is read or
// fetched for a text (no imports, icons stay links).
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"regexp"
	"runtime/debug"
	"runtime/metrics"
	"strings"
	"time"

	"github.com/d2lang/d2/d2ast"
	"github.com/d2lang/d2/d2graph"
	"github.com/d2lang/d2/d2layouts/d2dagrelayout"
	"github.com/d2lang/d2/d2layouts/d2elklayout"
	"github.com/d2lang/d2/d2layouts/d2talalayout"
	"github.com/d2lang/d2/d2lib"
	"github.com/d2lang/d2/d2parser"
	"github.com/d2lang/d2/d2renderers/d2svg"
	"github.com/d2lang/d2/d2themes/d2themescatalog"
)

// What one diagram may take. The server ends the program after its own, longer, wait.
const (
	maxMemory = 256 << 20
	maxStack  = 64 << 20
	maxTime   = 4 * time.Second
	maxSVG    = 4 << 20
)

type request struct {
	Text string `json:"text"`
	Dark bool   `json:"dark"`
}

type answer struct {
	SVG     string `json:"svg,omitempty"`
	Mistake string `json:"mistake,omitempty"`
	Line    int    `json:"line"`
}

func main() {
	debug.SetMemoryLimit(maxMemory)
	debug.SetMaxStack(maxStack)
	go endWhenTooLarge()
	var asked request
	if err := json.NewDecoder(os.Stdin).Decode(&asked); err != nil {
		fmt.Fprintln(os.Stderr, "caley-d2:", err)
		os.Exit(2)
	}
	if err := json.NewEncoder(os.Stdout).Encode(draw(asked)); err != nil {
		os.Exit(1)
	}
}

// The memory limit above only makes the garbage collector work harder: past it for real, the program ends.
func endWhenTooLarge() {
	sample := []metrics.Sample{{Name: "/memory/classes/heap/objects:bytes"}}
	for range time.Tick(10 * time.Millisecond) {
		if metrics.Read(sample); sample[0].Value.Uint64() > maxMemory {
			fmt.Fprintln(os.Stderr, "caley-d2: too much memory")
			os.Exit(3)
		}
	}
}

func draw(asked request) answer {
	ctx, cancel := context.WithTimeout(context.Background(), maxTime)
	defer cancel()
	theme := d2themescatalog.NeutralDefault.ID
	if asked.Dark {
		theme = d2themescatalog.DarkMauve.ID
	}
	// (the app's, whatever the text's own d2-config says: a theme of its own could not be read in the other scheme)
	pad, scale, still, bare := int64(8), 1.0, false, true
	diagram, _, err := d2lib.Compile(ctx, asked.Text, &d2lib.CompileOptions{
		LayoutResolver: layout, RouterResolver: router,
		ThemeID: &theme, Pad: &pad, Scale: &scale, Background: "transparent", AnimateTweens: &still,
	})
	if err != nil {
		return mistake(err)
	}
	if config := diagram.Config; config != nil {
		config.DarkThemeID, config.ThemeOverrides, config.DarkThemeOverrides = nil, nil, nil
	}
	svg, err := d2svg.Render(diagram, &d2svg.RenderOpts{
		ThemeID: &theme, Pad: &pad, Scale: &scale, Background: "transparent", NoXMLTag: &bare,
	})
	if err != nil {
		return mistake(err)
	}
	if len(svg) > maxSVG {
		return answer{Mistake: "the drawing is too large"}
	}
	return answer{SVG: string(svg)}
}

// The engine a text names. TALA tries several placements, here one after the other: a drawing takes one core.
func layout(engine string) (d2graph.LayoutGraph, error) {
	switch engine {
	case "dagre":
		return d2dagrelayout.DefaultLayout, nil
	case "elk":
		return d2elklayout.DefaultLayout, nil
	case "tala":
		return func(ctx context.Context, g *d2graph.Graph) error {
			return d2talalayout.Layout(ctx, g, &d2talalayout.Options{MaxConcurrency: 1})
		}, nil
	}
	return nil, fmt.Errorf("there is no layout engine %q, only dagre, elk and tala", engine)
}

// TALA draws the connections between separately laid out parts too; for the others D2 does.
func router(engine string) (d2graph.RouteEdges, error) {
	if engine == "tala" {
		return d2talalayout.RouteEdges, nil
	}
	return nil, nil
}

// "3:5: " in front of D2's messages: the line is told apart.
var place = regexp.MustCompile(`^(?:[^\s:]*:)?\d+:\d+: `)

func mistake(err error) answer {
	if errors.Is(err, context.DeadlineExceeded) {
		return answer{Mistake: "it takes too long to draw"}
	}
	// (its own words name each attempt and the limit that ended it)
	if strings.Contains(err.Error(), "TALA seed attempts failed") {
		return answer{Mistake: "TALA cannot lay this out, elk or dagre may"}
	}
	var parsed *d2parser.ParseError
	if errors.As(err, &parsed) && len(parsed.Errors) > 0 {
		return at(parsed.Errors[0])
	}
	var one d2ast.Error
	if errors.As(err, &one) {
		return at(one)
	}
	return answer{Mistake: err.Error()}
}

func at(e d2ast.Error) answer {
	return answer{Mistake: place.ReplaceAllString(e.Message, ""), Line: e.Range.Start.Line + 1}
}
