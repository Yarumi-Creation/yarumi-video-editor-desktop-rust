from manim import *

NAME = "Alex Morgan"  # param: Name
ROLE = "Director of Photography"  # param: Role
COLOR = "#8B5CF6"  # param: Bar color
HOLD = 2.0  # param: Seconds shown


class LowerThird(Scene):
    def construct(self):
        name = Text(NAME, weight=BOLD).scale(0.55)
        role = Text(ROLE).scale(0.35)
        text = VGroup(name, role).arrange(DOWN, aligned_edge=LEFT, buff=0.12)
        width = max(6, text.width + 0.6)
        bar = Rectangle(width=width, height=1.1, fill_color=COLOR, fill_opacity=0.9, stroke_width=0)
        bar.to_corner(DL, buff=0.6)
        text.move_to(bar).align_to(bar, LEFT).shift(RIGHT * 0.3)
        self.play(GrowFromEdge(bar, LEFT), run_time=0.6)
        self.play(FadeIn(text, shift=RIGHT * 0.3), run_time=0.5)
        self.wait(HOLD)
        self.play(FadeOut(text), ShrinkToCenter(bar), run_time=0.5)
