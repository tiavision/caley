package main

import (
	"regexp"
	"slices"
	"strings"
	"testing"
)

func svg(t *testing.T, text string, dark bool) string {
	t.Helper()
	drawn := draw(request{Text: text, Dark: dark})
	if drawn.SVG == "" {
		t.Fatalf("not drawn: %+v", drawn)
	}
	return drawn.SVG
}

func TestDraws(t *testing.T) {
	drawn := svg(t, "phone: My phone\nphone -> server: asks", false)
	if !strings.HasPrefix(drawn, "<svg ") || !strings.Contains(drawn, "My phone") || !strings.Contains(drawn, ` width="`) {
		t.Fatal(drawn[:200])
	}
}

// (the ids in a drawing are made from its text)
var looks = regexp.MustCompile(`#[0-9a-fA-F]{6}\b| (?:width|height|viewBox)="[^"]*"`)

func TestTheThemeIsTheApps(t *testing.T) {
	const plain = "a -> b"
	const own = "vars: {d2-config: {theme: 300; dark-theme: 300; pad: 500; layout-engine: elk; theme-overrides: {B1: \"#ff0000\"; N7: \"#ff0000\"}}}\n" + plain
	for _, dark := range []bool{false, true} {
		drawn := svg(t, own, dark)
		if strings.Contains(drawn, "#ff0000") || strings.Contains(drawn, "prefers-color-scheme") {
			t.Fatal("the text's theme is used")
		}
		if got, want := looks.FindAllString(drawn, -1), looks.FindAllString(svg(t, plain, dark), -1); !slices.Equal(got, want) {
			t.Fatalf("drawn differently: %q, not %q", got, want)
		}
	}
	if svg(t, plain, true) == svg(t, plain, false) {
		t.Fatal("light and dark look the same")
	}
}

func TestMistakes(t *testing.T) {
	for text, want := range map[string]answer{
		"a -> b\nc: {":          {Mistake: "maps must be terminated with }", Line: 2},
		"x\na: @/etc/host":      {Mistake: "imports are disabled", Line: 2},
		"layout: cycle\na -> b": {Mistake: "TALA engine", Line: 0},
		"...@/etc/passwd":       {Mistake: "imports are disabled", Line: 1},
		strings.Repeat("a: {", 5000) + strings.Repeat("}", 5000): {Mistake: "nesting depth", Line: 1},
		"a\nx: {shape: nothing}":                                 {Mistake: "shape", Line: 2},
	} {
		got := draw(request{Text: text})
		if !strings.Contains(got.Mistake, want.Mistake) || got.Line != want.Line || place.MatchString(got.Mistake) {
			t.Errorf("%.40q: %+v", text, got)
		}
	}
}
