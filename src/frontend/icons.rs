//! The application's icons, drawn as line shapes on a 16-unit grid so they
//! stay sharp at any display scale and take the text colour of either
//! theme. One stroke weight throughout; only Play and Pause are filled.
use eframe::egui::{self, Color32, Pos2, Shape, Stroke, vec2};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Plus,
    Gear,
    Play,
    Pause,
    Power,
    /// A folder with arrows both ways: the File Manager.
    Transfer,
    Wrench,
    Folder,
    File,
    Picture,
    Home,
    Download,
    Desktop,
    Network,
    Disk,
    Refresh,
    List,
    Grid,
    Search,
    Mail,
    Up,
    Info,
    Activity,
    ArrowRight,
    ArrowLeft,
    Check,
    Cross,
    Clock,
    /// The transport's: play in reverse, fast either way, a frame either
    /// way, to either end, and loop.
    Reverse,
    FastForward,
    Rewind,
    StepForward,
    StepBack,
    ToEnd,
    ToStart,
    Loop,
}

fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let steps = ((to - from).abs() * radius / 1.2).ceil().max(3.) as usize;
    (0..=steps)
        .map(|step| {
            let angle = from + (to - from) * step as f32 / steps as f32;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect()
}

/// Draw `icon` centred on `center`, `size` points across.
pub fn paint(painter: &egui::Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let u = size / 16.;
    let at = |x: f32, y: f32| center + vec2(x, y) * u;
    let stroke = Stroke::new(1.5 * u, color);
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let closed = |points: &[(f32, f32)]| {
        painter.add(Shape::closed_line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let filled = |points: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            color,
            Stroke::NONE,
        ));
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        painter.rect_stroke(
            egui::Rect::from_min_max(at(x0, y0), at(x1, y1)),
            1.5 * u,
            stroke,
            egui::StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Plus => {
            line(&[(-5.5, 0.), (5.5, 0.)]);
            line(&[(0., -5.5), (0., 5.5)]);
        }
        Icon::Gear => {
            for index in 0..8 {
                let angle = index as f32 * TAU / 8.;
                let direction = vec2(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + direction * 4.8 * u, center + direction * 7. * u],
                    Stroke::new(2.2 * u, color),
                );
            }
            painter.circle_stroke(center, 4.8 * u, stroke);
            painter.circle_stroke(center, 1.8 * u, stroke);
        }
        Icon::Play => filled(&[(-4.5, -6.5), (6.5, 0.), (-4.5, 6.5)]),
        Icon::Pause => {
            for x in [-5., 1.5] {
                painter.rect_filled(
                    egui::Rect::from_min_max(at(x, -6.), at(x + 3.5, 6.)),
                    0.5 * u,
                    color,
                );
            }
        }
        Icon::Power => {
            painter.add(Shape::line(
                arc(
                    center + vec2(0., 0.5) * u,
                    6. * u,
                    -PI / 2. + 0.7,
                    1.5 * PI - 0.7,
                ),
                stroke,
            ));
            line(&[(0., -7.), (0., -0.5)]);
        }
        Icon::Transfer => {
            closed(&[
                (-7.5, -6.),
                (-2.8, -6.),
                (-0.8, -4.),
                (7.5, -4.),
                (7.5, 6.),
                (-7.5, 6.),
            ]);
            let thin = Stroke::new(1.1 * u, color);
            for (dir, y) in [(1., -0.8), (-1., 2.8)] {
                painter.line_segment([at(-4. * dir, y), at(4. * dir, y)], thin);
                painter.add(Shape::line(
                    vec![
                        at(2.6 * dir, y - 1.5),
                        at(4. * dir, y),
                        at(2.6 * dir, y + 1.5),
                    ],
                    thin,
                ));
            }
        }
        Icon::Wrench => {
            // Lying on the diagonal: a round head with an open jaw at the
            // upper right, a straight handle with a rounded end.
            let head = at(2.5, -2.5);
            let (radius, half_handle, half_jaw) = (4.3 * u, 1.6 * u, 1.9 * u);
            let handle = PI * 0.75;
            let along = vec2(handle.cos(), handle.sin());
            let end = head + along * 10.4 * u;
            let jaw = (half_jaw / radius).asin();
            let neck = (half_handle / radius).asin();
            let mut outline = arc(head, radius, handle - PI + jaw, handle - neck);
            outline.extend(arc(end, half_handle, handle - PI / 2., handle + PI / 2.));
            outline.extend(arc(head, radius, handle + neck, handle + PI - jaw));
            let depth = along * (radius * jaw.cos() - 0.4 * u);
            let (last, first) = (outline[outline.len() - 1], outline[0]);
            outline.push(last + depth);
            outline.push(first + depth);
            painter.add(Shape::closed_line(outline, stroke));
        }
        Icon::Folder => closed(&[
            (-7., -5.5),
            (-2.5, -5.5),
            (-0.8, -3.5),
            (7., -3.5),
            (7., 5.5),
            (-7., 5.5),
        ]),
        Icon::File => {
            closed(&[(-5., -7.), (1.5, -7.), (5., -3.5), (5., 7.), (-5., 7.)]);
            line(&[(1.5, -7.), (1.5, -3.5), (5., -3.5)]);
        }
        Icon::Picture => {
            rect(-7., -5.5, 7., 5.5);
            line(&[(-6.5, 3.5), (-2.5, -0.5), (0.8, 2.6), (3., 0.8), (6.5, 4.)]);
            painter.circle_filled(at(3.2, -2.4), 1.2 * u, color);
        }
        Icon::Home => {
            line(&[(-7., 0.5), (0., -6.5), (7., 0.5)]);
            line(&[(-5., -0.8), (-5., 6.5), (5., 6.5), (5., -0.8)]);
        }
        Icon::Download => {
            line(&[(0., -7.), (0., 2.5)]);
            line(&[(-3.8, -1.3), (0., 2.5), (3.8, -1.3)]);
            line(&[(-6., 6.5), (6., 6.5)]);
        }
        Icon::Desktop => {
            rect(-7., -6., 7., 3.);
            line(&[(0., 3.), (0., 6.5)]);
            line(&[(-3.5, 6.5), (3.5, 6.5)]);
        }
        Icon::Network => {
            rect(-2., -7., 2., -3.5);
            rect(-7., 3.5, -3., 7.);
            rect(3., 3.5, 7., 7.);
            line(&[(0., -3.5), (0., 0.)]);
            line(&[(-5., 3.5), (-5., 0.), (5., 0.), (5., 3.5)]);
        }
        Icon::Disk => {
            // A hard disk drive seen from the front: the case, the line
            // of its platter bay, and the activity light.
            rect(-7., -5., 7., 5.);
            line(&[(-7., 1.), (7., 1.)]);
            painter.circle_filled(at(4.3, 3.), 1. * u, color);
            line(&[(-4.5, 3.), (0.5, 3.)]);
        }
        Icon::Refresh => {
            // A circle open at the top right, turning clockwise into an
            // arrowhead at the gap.
            let radius = 5.5 * u;
            let (from, to) = (-PI * 0.2, PI * 1.45);
            painter.add(Shape::line(arc(center, radius, from, to), stroke));
            let radial = vec2(to.cos(), to.sin());
            let tangent = vec2(-to.sin(), to.cos());
            let end = center + radial * radius;
            painter.add(Shape::convex_polygon(
                vec![
                    end + tangent * 3.2 * u,
                    end + radial * 2.6 * u - tangent * 0.8 * u,
                    end - radial * 2.6 * u - tangent * 0.8 * u,
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::List => {
            for y in [-4.5, 0., 4.5] {
                line(&[(-6.5, y), (6.5, y)]);
            }
        }
        Icon::Grid => {
            for (x, y) in [(-6.5, -6.5), (1.5, -6.5), (-6.5, 1.5), (1.5, 1.5)] {
                rect(x, y, x + 5., y + 5.);
            }
        }
        Icon::Search => {
            painter.circle_stroke(at(-1.5, -1.5), 4.5 * u, stroke);
            line(&[(1.8, 1.8), (6.5, 6.5)]);
        }
        Icon::Mail => {
            rect(-7., -5., 7., 5.);
            line(&[(-6.5, -4.5), (0., 0.8), (6.5, -4.5)]);
        }
        Icon::Up => {
            line(&[(0., 6.), (0., -6.)]);
            line(&[(-4.5, -1.5), (0., -6.), (4.5, -1.5)]);
        }
        Icon::Info => {
            painter.circle_stroke(center, 6.5 * u, stroke);
            line(&[(0., -0.8), (0., 3.8)]);
            painter.circle_filled(at(0., -3.6), 1. * u, color);
        }
        Icon::Activity => line(&[
            (-7., 0.5),
            (-3.5, 0.5),
            (-1.5, -5.5),
            (1.5, 5.5),
            (3.5, 0.5),
            (7., 0.5),
        ]),
        Icon::ArrowRight => {
            line(&[(-6., 0.), (6., 0.)]);
            line(&[(1.5, -4.5), (6., 0.), (1.5, 4.5)]);
        }
        Icon::ArrowLeft => {
            line(&[(6., 0.), (-6., 0.)]);
            line(&[(-1.5, -4.5), (-6., 0.), (-1.5, 4.5)]);
        }
        Icon::Check => line(&[(-5.5, 0.5), (-1.5, 4.5), (6., -4.5)]),
        Icon::Cross => {
            line(&[(-4.5, -4.5), (4.5, 4.5)]);
            line(&[(4.5, -4.5), (-4.5, 4.5)]);
        }
        Icon::Clock => {
            painter.circle_stroke(center, 6.5 * u, stroke);
            line(&[(0., -3.8), (0., 0.), (2.8, 1.8)]);
        }
        Icon::Reverse => filled(&[(4.5, -6.5), (-6.5, 0.), (4.5, 6.5)]),
        Icon::FastForward => {
            filled(&[(-7., -5.5), (0., 0.), (-7., 5.5)]);
            filled(&[(0., -5.5), (7., 0.), (0., 5.5)]);
        }
        Icon::Rewind => {
            filled(&[(7., -5.5), (0., 0.), (7., 5.5)]);
            filled(&[(0., -5.5), (-7., 0.), (0., 5.5)]);
        }
        Icon::StepForward | Icon::StepBack | Icon::ToEnd | Icon::ToStart => {
            // A triangle and a bar: the bar behind the triangle steps a
            // frame, the bar ahead of it is the end it goes to.
            let forward = matches!(icon, Icon::StepForward | Icon::ToEnd);
            let bar_ahead = matches!(icon, Icon::ToEnd | Icon::ToStart);
            let d = if forward { 1. } else { -1. };
            let bar = if bar_ahead { 4. * d } else { -6. * d };
            let tip = if bar_ahead { 3.5 * d } else { 6. * d };
            let back = if bar_ahead { -6. * d } else { -3.5 * d };
            filled(&[(back, -6.), (tip, 0.), (back, 6.)]);
            let (x0, x1) = if bar < 0. {
                (bar - 2.5, bar)
            } else {
                (bar, bar + 2.5)
            };
            painter.rect_filled(
                egui::Rect::from_min_max(at(x0.min(x1), -6.), at(x0.max(x1), 6.)),
                0.5 * u,
                color,
            );
        }
        Icon::Loop => {
            // Round a rectangle anticlockwise, with the arrowhead closing
            // it at the top.
            line(&[
                (-1.5, -4.),
                (-6.5, -4.),
                (-6.5, 4.),
                (6.5, 4.),
                (6.5, -4.),
                (3.5, -4.),
            ]);
            filled(&[(3.5, -7.), (0., -4.), (3.5, -1.)]);
        }
    }
}
