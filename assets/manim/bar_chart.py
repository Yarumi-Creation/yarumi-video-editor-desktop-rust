import csv
import json

from manim import *

DATA = ""  # param file: Data (CSV or JSON)
COLOR = "#8B5CF6"  # param: Bar color


def read(path):
    """Pairs of name and number: a CSV's first two columns, or a JSON object or list of pairs."""
    if not path:
        return [("Mon", 3), ("Tue", 7), ("Wed", 5), ("Thu", 9)]
    with open(path, encoding="utf-8-sig", newline="") as f:
        if path.lower().endswith(".json"):
            data = json.load(f)
            return [(str(k), float(v)) for k, v in (data.items() if isinstance(data, dict) else data)]
        rows = []
        for row in csv.reader(f):
            try:
                rows.append((row[0], float(row[1])))
            except (IndexError, ValueError):
                pass  # a heading or an empty line
        return rows


class BarChartFromData(Scene):
    def construct(self):
        rows = read(DATA)
        top = max(value for _, value in rows) or 1
        step = 11 / len(rows)
        bars = VGroup()
        texts = VGroup()
        for i, (name, value) in enumerate(rows):
            bar = Rectangle(
                width=step * 0.7, height=max(4.5 * value / top, 0.02), fill_color=COLOR, fill_opacity=1, stroke_width=0
            )
            bar.move_to([(i - (len(rows) - 1) / 2) * step, -2.5, 0], aligned_edge=DOWN)
            label = Text(name).scale(0.45).next_to(bar, DOWN, buff=0.2)
            number = Text(f"{value:g}", weight=BOLD).scale(0.45).next_to(bar, UP, buff=0.15)
            for text in (label, number):
                if text.width > step * 0.95:
                    text.scale_to_fit_width(step * 0.95)
            bars.add(bar)
            texts.add(VGroup(label, number))
        self.play(LaggedStart(*[GrowFromEdge(bar, DOWN) for bar in bars], lag_ratio=0.15), run_time=2)
        self.play(FadeIn(texts))
        self.wait(1.5)
