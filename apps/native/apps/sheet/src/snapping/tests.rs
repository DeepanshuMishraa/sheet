use super::{Guide, Snapping};

fn snapping(rect: [f32; 4], targets: &[[f32; 4]]) -> Snapping {
    Snapping { rect, targets: targets.to_vec(), ..Default::default() }
}

#[test]
fn an_edge_within_reach_catches_and_draws_one_guide_across_both_boxes() {
    let mut snap = snapping([0., 200., 50., 50.], &[[100., 0., 80., 40.]]);
    assert_eq!(snap.apply([96., 0.], 6.), [100., 0.]);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 100., from: 0., to: 250. }]);
}

#[test]
fn centres_catch_each_other_on_whole_points() {
    let mut snap = snapping([0., 0., 51., 20.], &[[100., 100., 100., 100.]]);
    let moved = snap.apply([123., 138.], 3.);
    // Exactly centred would be x = 124.5, which layout cannot draw.
    assert_eq!(moved, [125., 140.]);
    assert_eq!(snap.guides.len(), 2);
}

#[test]
fn boxes_abut_but_a_centre_ignores_an_edge() {
    let target = [[100., 0., 100., 100.]];
    let mut snap = snapping([0., 300., 40., 40.], &target);
    // Its right edge meets the target's left edge.
    assert_eq!(snap.apply([58., 0.], 6.), [60., 0.]);
    // Its centre over the target's left edge is not an alignment.
    assert_eq!(snap.apply([80., 0.], 6.), [80., 0.]);
    assert!(snap.guides.is_empty());
}

#[test]
fn the_nearest_line_wins_and_nothing_catches_out_of_reach() {
    let mut snap = snapping([0., 500., 10., 10.], &[[100., 0., 50., 50.], [103., 60., 50., 50.]]);
    assert_eq!(snap.apply([102., 0.], 6.)[0], 103.);
    assert_eq!(snap.apply([30., 0.], 6.), [30., 0.]);
}

#[test]
fn targets_on_one_line_share_a_guide() {
    let mut snap = snapping([0., 100., 30., 30.], &[[50., 0., 20., 20.], [50., 200., 60., 20.]]);
    snap.apply([49., 0.], 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 50., from: 0., to: 220. }]);
}

#[test]
fn zoomed_in_a_centre_that_cannot_be_drawn_is_not_claimed() {
    // At 16x, half a point is 8 screen points: far enough to see the guide miss.
    let reach = super::REACH / 16.;
    let mut snap = snapping([0., 0., 51., 20.], &[[100., 100., 100., 100.]]);
    assert_eq!(snap.apply([124.4, 0.], reach), [124.4, 0.]);
    assert!(snap.guides.is_empty());
    // An edge that whole points can meet still catches.
    assert_eq!(snap.apply([99.8, 0.], reach), [100., 0.]);
    assert_eq!(snap.guides.len(), 1);
}

#[test]
fn a_dragged_edge_snaps_to_a_target_edge_and_draws_one_guide() {
    let mut snap = snapping([0., 0., 50., 50.], &[[100., 0., 60., 60.]]);
    let (delta, lines) = snap.apply_resize([1, 0], [44., 0.], 6.);
    assert_eq!(delta, [50., 0.]);
    snap.guide_resize([1, 0], lines, Some([0., 0., 100., 50.]), 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 100., from: 0., to: 60. }]);
}

#[test]
fn a_left_edge_snaps_to_a_right_edge_and_a_centre_line_catches_an_edge() {
    let mut snap = snapping([200., 0., 50., 50.], &[[100., 0., 40., 40.]]);
    let (delta, lines) = snap.apply_resize([-1, 0], [-57., 0.], 6.);
    assert_eq!(delta, [-60., 0.]);
    snap.guide_resize([-1, 0], lines, Some([140., 0., 110., 50.]), 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 140., from: 0., to: 50. }]);

    let mut snap = snapping([0., 0., 50., 20.], &[[110., 100., 100., 100.]]);
    let (delta, lines) = snap.apply_resize([1, 0], [106., 0.], 6.);
    assert_eq!(delta, [110., 0.]);
    snap.guide_resize([1, 0], lines, Some([0., 0., 160., 20.]), 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 160., from: 0., to: 200. }]);
}

#[test]
fn a_corner_snaps_both_edges_and_catches_on_both_axes() {
    let mut snap = snapping([0., 0., 50., 50.], &[[100., 120., 60., 60.]]);
    let (delta, lines) = snap.apply_resize([1, 1], [48., 68.], 6.);
    assert_eq!(delta, [50., 70.]);
    snap.guide_resize([1, 1], lines, Some([0., 0., 100., 120.]), 6.);
    assert_eq!(snap.guides, [
        Guide { vertical: true, at: 100., from: 0., to: 180. },
        Guide { vertical: false, at: 120., from: 0., to: 160. },
    ]);
}

#[test]
fn a_snap_that_would_shrink_below_minimum_size_or_miss_the_line_is_ignored() {
    // Catching the target's right edge at 10 from a box starting at x=20 would need width -5.
    let snap = snapping([20., 0., 5., 5.], &[[0., 0., 10., 10.]]);
    assert_eq!(snap.apply_resize([1, 0], [-13., 0.], 6.), ([-13., 0.], [None; 2]));

    let snap = snapping([0., 0., 50., 50.], &[[100., 0., 60., 60.]]);
    assert_eq!(snap.apply_resize([1, 0], [30., 0.], 6.), ([30., 0.], [None; 2]));
}

#[test]
fn zoomed_in_a_centre_that_cannot_be_drawn_does_not_catch_a_resize() {
    let reach = super::REACH / 16.;
    let snap = snapping([0., 0., 50., 20.], &[[100., 100., 101., 100.]]);
    // The target centre is x=150.5; rounding the width can only land on 150 or 151.
    assert_eq!(snap.apply_resize([1, 0], [100.6, 0.], reach), ([100.6, 0.], [None; 2]));
}
