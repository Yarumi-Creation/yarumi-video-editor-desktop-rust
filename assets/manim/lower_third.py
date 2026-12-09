from manim import *


class LowerThird(Scene):
    def construct(self):
        bar = Rectangle(width=6, height=1.1, fill_color=PURPLE, fill_opacity=0.9, stroke_width=0)
        bar.to_corner(DL, buff=0.6)
        name = Text("Alex Morgan", weight=BOLD).scale(0.55)
        role = Text("Director of Photography").scale(0.35)
        text = VGroup(name, role).arrange(DOWN, aligned_edge=LEFT, buff=0.12)
        text.move_to(bar).align_to(bar, LEFT).shift(RIGHT * 0.3)
        self.play(GrowFromEdge(bar, LEFT), run_time=0.6)
        self.play(FadeIn(text, shift=RIGHT * 0.3), run_time=0.5)
        self.wait(2)
        self.play(FadeOut(text), ShrinkToCenter(bar), run_time=0.5)
