use super::*;
use crate::ui::widgets::CtlPop;

const DT: f32 = 1.0 / 60.0;
const FIXED: f32 = 1000.0;

/// The kinds of line there are: both ways, held at each kind of edge, controls of different sizes, and one
/// that gets wider while it has the focus.
fn lines(pop: &CtlPop<3>, frame: usize) -> Vec<ControlLine<3>> {
    let wide = 60.0 + (frame as f32 * 12.0).min(240.0);
    let sizes = [(260.0, 60.0), (wide, 60.0), (90.0, 40.0)];
    let mut out = Vec::new();
    for way in [Way::Row, Way::Column] {
        for edge in [Edge::Start(96.0), Edge::End(FIXED), Edge::Middle(700.0), Edge::After(FIXED, 28.0), Edge::Before(FIXED, 28.0)] {
            let (x, y) = if way == Way::Row { (edge, Edge::Start(500.0)) } else { (Edge::Before(FIXED, 28.0), edge) };
            for n in [1, 2, 3] {
                out.push(ControlLine { way, x, y, gap: 16.0, sizes, n, pops: pop.pops(0.0) });
            }
        }
    }
    out
}

fn along(way: Way, r: Rect) -> (f32, f32) {
    match way { Way::Row => (r.x, r.x + r.w), Way::Column => (r.y, r.y + r.h) }
}

/// Walks the focus over the controls, also turned round after a few frames.
fn walk(mut each: impl FnMut(&CtlPop<3>, usize, Option<usize>)) {
    let mut pop = CtlPop::<3>::new();
    let mut frame = 0;
    for (focus, frames) in [(Some(0), 40), (Some(1), 40), (Some(2), 3), (Some(1), 3), (Some(2), 40), (Some(0), 5), (None, 40)] {
        for _ in 0..frames {
            pop.step(focus, DT);
            frame += 1;
            each(&pop, frame, focus);
        }
    }
}

#[test]
fn two_controls_are_never_closer_than_the_gap_and_the_focused_one_stands_still() {
    walk(|pop, frame, focus| for line in lines(pop, frame) {
        for i in 1..line.n {
            let (a, b) = (along(line.way, line.face(i - 1)), along(line.way, line.face(i)));
            assert!(b.0 - a.1 >= line.gap - 0.01, "{:?} with {} controls, {focus:?}: {a:?} {b:?}", line.way, line.n);
        }
    });
    let mut pop = CtlPop::<3>::new();
    for _ in 0..90 { pop.step(Some(1), DT); }
    for line in lines(&pop, 90).into_iter().filter(|line| line.n > 1) {
        let (at, rest) = (line.stands(1), line.rest(1));
        assert!((at.x - rest.x).abs() < 0.01 && (at.y - rest.y).abs() < 0.01);
    }
}

#[test]
fn no_control_comes_closer_to_what_cannot_move() {
    walk(|pop, frame, _| for line in lines(pop, frame) {
        for (edge, of) in [(line.x, Way::Row), (line.y, Way::Column)] {
            for i in 0..line.n {
                let (start, end) = along(of, line.face(i));
                match edge {
                    Edge::After(at, distance) => assert!(start - at >= distance - 0.01, "{start} after {at}"),
                    Edge::Before(at, distance) => assert!(at - end >= distance - 0.01, "{end} before {at}"),
                    _ => {}
                }
            }
        }
    });
}

/// Every page with a line of controls draws it by [`CtlPop`]: it asks for frames as long as a control grows or
/// shrinks, and for none once they stand.
#[test]
fn a_pop_asks_for_frames_while_it_moves_and_for_none_at_rest() {
    let mut pop = CtlPop::<3>::new();
    for focus in [Some(0), Some(2), None] {
        let (_, moving) = nj_machine::idle::scoped_motion(|| pop.step(focus, DT));
        assert!(moving, "a pop that starts must not freeze on its first frame");
        for _ in 0..180 { pop.step(focus, DT); }
        let (_, moving) = nj_machine::idle::scoped_motion(|| pop.step(focus, DT));
        assert!(!moving, "a settled pop must let the page rest, {focus:?}");
    }
}

/// The pointer goes to another control and rests on any point of it: the focus moves there once, although
/// the control moves back to its place for it.
#[test]
fn a_pointer_on_another_control_moves_the_focus_there_once() {
    for (kind, first) in lines(&CtlPop::new(), 0).iter().enumerate() {
        for from in 0..first.n {
            for to in (0..first.n).filter(|&to| to != from) {
                for tenth in 0..20 {
                    let mut pop = CtlPop::<3>::new();
                    for _ in 0..60 { pop.step(Some(from), DT); }
                    let target = lines(&pop, 0)[kind].face(to);
                    let (x, y) = (target.x + target.w * (tenth as f32 + 0.5) / 20.0, target.y + target.h * (tenth as f32 + 0.5) / 20.0);
                    let (mut focus, mut moves) = (from, 0);
                    for _ in 0..60 {
                        let line = lines(&pop, 0)[kind];
                        let under = (0..line.n).find(|&i| {
                            let r = line.face(i);
                            x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
                        });
                        if let Some(i) = under.filter(|&i| i != focus) { focus = i; moves += 1; }
                        pop.step(Some(focus), DT);
                    }
                    assert_eq!((focus, moves), (to, 1), "{:?} {kind}, from {from}, {tenth} twentieths in", first.way);
                }
            }
        }
    }
}
