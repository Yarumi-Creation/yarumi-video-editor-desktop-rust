from manim import *


class TitleCard(Scene):
    def construct(self):
        title = Text("Chapter One", weight=BOLD).scale(1.4)
        subtitle = Text("Where it all begins", color=GRAY_B).scale(0.6)
        subtitle.next_to(title, DOWN, buff=0.4)
        line = Line(LEFT * 3, RIGHT * 3, color=PURPLE).next_to(title, DOWN, buff=0.15)
        self.play(Write(title), run_time=1.2)
        self.play(Create(line), FadeIn(subtitle, shift=UP * 0.2))
        self.wait(1.5)
        self.play(FadeOut(VGroup(title, line, subtitle)))
