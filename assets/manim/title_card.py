from manim import *

TITLE = "Chapter One"  # param: Title
SUBTITLE = "Where it all begins"  # param: Subtitle
COLOR = "#8B5CF6"  # param: Line color
HOLD = 1.5  # param: Seconds shown


class TitleCard(Scene):
    def construct(self):
        title = Text(TITLE, weight=BOLD).scale(1.4)
        subtitle = Text(SUBTITLE, color=GRAY_B).scale(0.6)
        subtitle.next_to(title, DOWN, buff=0.4)
        line = Line(LEFT * 3, RIGHT * 3, color=COLOR).next_to(title, DOWN, buff=0.15)
        self.play(Write(title), run_time=1.2)
        self.play(Create(line), FadeIn(subtitle, shift=UP * 0.2))
        self.wait(HOLD)
        self.play(FadeOut(VGroup(title, line, subtitle)))
