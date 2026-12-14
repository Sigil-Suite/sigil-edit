// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The 3D view (SE-76; 11.4, 11.5, 11.7, 11.9, 11.10), as pure rules: what
//! it draws of a series and its RT objects, in patient space, and how the
//! camera puts that on screen. `sigiledit-render` draws the result: the
//! slab's projection of the volume on the GPU, and the rest over it on the
//! CPU.
//!
//! - [`placement`]: the volume's box in patient coordinates, the current
//!   slice's plane and its *Slice plane n / N* readout, and where the
//!   orientation labels sit.
//! - [`volume_grid`]: the series on a regular grid for the GPU's volume
//!   texture, never interpolated across a missing-slice gap.
//! - [`slab`]: the slab's thickness, mode (MIP, MinIP, Average) and depth,
//!   and the CPU reference of the shader's ray.
//! - [`stacking`]: structures' contours on the slice plane shown, and their
//!   occupancy grids for surfaces.
//! - [`isosurface`]: the surface at a level: the dose's, and a structure's.
//! - [`beams`]: the plan's isocentres, central axes and field outlines.
//! - [`camera`]: orbit, roll, zoom, pan, fit and the standard views.
//! - [`figure`]: the orientation figure.
//!
//! [`Layers3d`] holds the 3D view's choices; [`scene`] builds what it draws
//! from them, a pure function of its inputs ([`SceneInputs`]); [`project`]
//! puts it on screen. Nothing here changes a file.

pub mod beams;
pub mod camera;
pub mod figure;
pub mod isosurface;
pub mod placement;
pub mod slab;
pub mod stacking;
pub mod volume_grid;

use super::view::Size;
use super::volume::{Vec3, dot};
use super::window_level::WindowLevel;
use beams::Beam3d;
use camera::Camera;
use figure::{FigureInset, OUTLINE, RING};
use isosurface::Mesh;
use placement::{EDGES, VolumeBox};
use slab::Slab;

/// The box's edges' colour: the viewports' muted text, #A6A6AD, a little
/// see-through.
pub const BOX_COLOUR: [u8; 4] = [0xA6, 0xA6, 0xAD, 200];

/// The viewports' accent, #DB8FDB: the slice plane's outline, and its fill
/// at [`PLANE_ALPHA`].
pub const ACCENT: [u8; 3] = [0xDB, 0x8F, 0xDB];

/// The slice plane's fill's alpha: translucent.
pub const PLANE_ALPHA: u8 = 70;

/// A beam's central axis and isocentre, as the 2D views draw them: #5AD2F4.
pub const BEAM_COLOUR: [u8; 3] = [0x5A, 0xD2, 0xF4];

/// The selected beam's axis, as the board highlights it: #F2B35B.
pub const SELECTED_BEAM_COLOUR: [u8; 3] = [0xF2, 0xB3, 0x5B];

/// A field outline's alpha: its lines to the source are lighter.
pub const OUTLINE_ALPHA: u8 = 230;

/// The alpha of a field outline's edges to the source.
pub const EDGE_ALPHA: u8 = 110;

/// A structure's surface's alpha.
pub const SURFACE_ALPHA: u8 = 150;

/// The patient's outline's surface's alpha (an EXTERNAL structure, such as
/// Body): faint, so the structures and the volume inside it still show
/// (bug 1034).
pub const EXTERNAL_SURFACE_ALPHA: u8 = 36;

/// The dose's isodose surface's alpha.
pub const DOSE_SURFACE_ALPHA: u8 = 130;

/// A contour's line width, in logical pixels.
pub const CONTOUR_WIDTH: f32 = 1.5;

/// A beam's lines' width, and a selected beam's.
pub const BEAM_WIDTH: f32 = 1.5;

/// A selected beam's axis's width.
pub const SELECTED_BEAM_WIDTH: f32 = 3.0;

/// The isocentre's dot's radius, in logical pixels.
pub const ISOCENTRE_RADIUS: f32 = 3.5;

/// A line in patient space: a contour stacked in 3D, a beam's axis, the
/// box's edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Line3 {
    /// Its points, in LPS mm.
    pub points: Vec<Vec3>,
    /// Whether the last point joins the first.
    pub closed: bool,
    /// Its colour: red, green, blue, alpha.
    pub colour: [u8; 4],
    /// Its width, in logical pixels.
    pub width: f32,
}

/// A triangle in patient space: a surface's, or the slice plane's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face3 {
    /// Its corners, in LPS mm.
    pub corners: [Vec3; 3],
    /// Its normal, when it is shaded by the light from the viewer; `None`
    /// for a flat fill, such as the slice plane.
    pub normal: Option<Vec3>,
    /// Its colour.
    pub colour: [u8; 4],
}

/// A dot in patient space, its size in pixels: the isocentre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot3 {
    /// Where.
    pub at: Vec3,
    /// Its radius, in logical pixels.
    pub radius: f32,
    /// Its colour.
    pub colour: [u8; 4],
}

/// The 3D view's choices (the Layers panel's and the toolbar's), in memory
/// only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layers3d {
    /// Whether the volume's slab projection is drawn.
    pub volume: bool,
    /// The Structures section's *Surfaces*: off at first.
    pub surfaces: bool,
    /// The Plan section's *Beams & isocenter*: on at first.
    pub beams_isocentre: bool,
    /// The Plan section's *Field outlines*: off at first.
    pub field_outlines: bool,
    /// The Dose section's *3D surface level*, in % of the reference; `None`
    /// until chosen, which draws the highest level shown.
    pub isodose_level: Option<f64>,
    /// The slab.
    pub slab: Slab,
    /// The 3D view's own window/level; `None` until the view is first drawn,
    /// when it takes the 2D views'.
    pub window: Option<WindowLevel>,
}

impl Default for Layers3d {
    fn default() -> Self {
        Layers3d {
            volume: true,
            surfaces: false,
            beams_isocentre: true,
            field_outlines: false,
            isodose_level: None,
            slab: Slab::default(),
            window: None,
        }
    }
}

/// The isodose surface's level, in %, among `levels` (each its % and
/// whether its line shows), with `chosen` the user's choice: it when it is
/// among them; else the highest level shown; else the highest; `None` with
/// no levels.
pub fn surface_level(levels: &[(f64, bool)], chosen: Option<f64>) -> Option<f64> {
    chosen
        .filter(|chosen| {
            levels
                .iter()
                .any(|(level, _)| (level - chosen).abs() < 1e-9)
        })
        .or_else(|| {
            levels
                .iter()
                .find(|(_, shown)| *shown)
                .map(|(level, _)| *level)
        })
        .or_else(|| levels.first().map(|(level, _)| *level))
}

/// A surface to draw: its mesh and colour.
#[derive(Clone, Copy, Debug)]
pub struct Surface<'a> {
    /// The mesh.
    pub mesh: &'a Mesh,
    /// Its colour.
    pub colour: [u8; 3],
    /// Its alpha.
    pub alpha: u8,
}

/// What the 3D view draws, before it is put in patient space: each part
/// already chosen by the Layers panel and the frame-of-reference check.
#[derive(Clone, Debug)]
pub struct SceneInputs<'a> {
    /// The volume's box.
    pub volume: VolumeBox,
    /// The current slice's plane, if any.
    pub plane: Option<[Vec3; 4]>,
    /// The structures' contours on the slice plane shown.
    pub contours: Vec<Line3>,
    /// The surfaces: the structures' and the dose's.
    pub surfaces: Vec<Surface<'a>>,
    /// The beams.
    pub beams: Vec<Beam3d>,
    /// Whether the beams' field outlines are drawn.
    pub field_outlines: bool,
}

/// What the 3D view draws, in patient space.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene3d {
    /// The lines, in drawing order: the box, the plane's outline, the
    /// contours, the beams.
    pub lines: Vec<Line3>,
    /// The triangles: the plane's and the surfaces'.
    pub faces: Vec<Face3>,
    /// The isocentres.
    pub dots: Vec<Dot3>,
    /// The orientation labels and where each sits.
    pub labels: [(&'static str, Vec3); 6],
}

/// The scene of `inputs`: see the module description.
pub fn scene(inputs: &SceneInputs) -> Scene3d {
    let mut lines: Vec<Line3> = EDGES
        .iter()
        .map(|(a, b)| Line3 {
            points: vec![inputs.volume.corners[*a], inputs.volume.corners[*b]],
            closed: false,
            colour: BOX_COLOUR,
            width: 1.0,
        })
        .collect();
    let mut faces = Vec::new();
    let [r, g, b] = ACCENT;
    if let Some(plane) = inputs.plane {
        for corners in [
            [plane[0], plane[1], plane[2]],
            [plane[0], plane[2], plane[3]],
        ] {
            faces.push(Face3 {
                corners,
                normal: None,
                colour: [r, g, b, PLANE_ALPHA],
            });
        }
        lines.push(Line3 {
            points: plane.to_vec(),
            closed: true,
            colour: [r, g, b, 255],
            width: 1.5,
        });
    }
    lines.extend(inputs.contours.iter().cloned());
    for surface in &inputs.surfaces {
        let [r, g, b] = surface.colour;
        faces.extend(
            surface
                .mesh
                .triangles
                .iter()
                .zip(&surface.mesh.normals)
                .map(|(corners, normal)| Face3 {
                    corners: *corners,
                    normal: Some(*normal),
                    colour: [r, g, b, surface.alpha],
                }),
        );
    }
    let mut dots = Vec::new();
    for beam in &inputs.beams {
        let ([r, g, b], width) = if beam.selected {
            (SELECTED_BEAM_COLOUR, SELECTED_BEAM_WIDTH)
        } else {
            (BEAM_COLOUR, BEAM_WIDTH)
        };
        lines.push(Line3 {
            points: beam.axis.to_vec(),
            closed: false,
            colour: [r, g, b, 255],
            width,
        });
        if inputs.field_outlines
            && let Some(outline) = &beam.outline
        {
            for polygon in &outline.polygons {
                lines.push(Line3 {
                    points: polygon.clone(),
                    closed: true,
                    colour: [r, g, b, OUTLINE_ALPHA],
                    width: BEAM_WIDTH,
                });
            }
            // Four lines from the source, to the corners of the rectangle
            // that bounds the aperture: one to each corner of an MLC's
            // aperture would be over a hundred, and hide it.
            for corner in outline.bounds.into_iter().flatten() {
                lines.push(Line3 {
                    points: vec![outline.source, corner],
                    closed: false,
                    colour: [r, g, b, EDGE_ALPHA],
                    width: 1.0,
                });
            }
        }
        dots.push(Dot3 {
            at: beam.isocentre,
            radius: ISOCENTRE_RADIUS,
            colour: [r, g, b, 255],
        });
    }
    Scene3d {
        lines,
        faces,
        dots,
        labels: inputs.volume.labels(),
    }
}

/// A line on screen, in physical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenLine {
    /// Its points.
    pub points: Vec<(f32, f32)>,
    /// Whether the last point joins the first.
    pub closed: bool,
    /// Its colour.
    pub colour: [u8; 4],
    /// Its width.
    pub width: f32,
}

/// A triangle on screen, in physical pixels, shaded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenFace {
    /// Its corners.
    pub corners: [(f32, f32); 3],
    /// Its depth: its centre's, larger further.
    pub depth: f64,
    /// Its colour, shaded.
    pub colour: [u8; 4],
}

/// A capsule on screen, in physical pixels: a disc swept from `a` to `b`,
/// filled and outlined. A dot when `a` is `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenCapsule {
    /// One end.
    pub a: (f32, f32),
    /// The other end.
    pub b: (f32, f32),
    /// Its radius.
    pub radius: f32,
    /// Its depth, for drawing the nearest last.
    pub depth: f64,
    /// Its fill.
    pub fill: [u8; 4],
    /// Its outline; alpha 0 for none.
    pub outline: [u8; 4],
}

/// An orientation label on screen, in logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenLabel {
    /// *R*, *L*, *A*, *P*, *H* or *F*.
    pub text: &'static str,
    /// Where its centre is.
    pub at: (f32, f32),
}

/// What the 3D view draws, on screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectedScene {
    /// The triangles.
    pub faces: Vec<ScreenFace>,
    /// The lines, in drawing order.
    pub lines: Vec<ScreenLine>,
    /// The isocentres.
    pub dots: Vec<ScreenCapsule>,
    /// The orientation figure, furthest part first, and its ring.
    pub figure: Vec<ScreenCapsule>,
    /// The figure's ring.
    pub ring: Option<ScreenLine>,
    /// The orientation labels.
    pub labels: Vec<ScreenLabel>,
}

/// How bright a face is lit, from the light at the viewer, by its normal:
/// a quarter in shadow, full facing the viewer, either side.
pub fn lambert(normal: Vec3, into: Vec3) -> f64 {
    0.35 + 0.65 * dot(normal, into).abs()
}

/// The points of a circle of `radius` about `centre`, for its outline.
fn circle(centre: (f32, f32), radius: f32) -> Vec<(f32, f32)> {
    (0..48)
        .map(|i| {
            let angle = i as f32 / 48.0 * std::f32::consts::TAU;
            (
                centre.0 + radius * angle.cos(),
                centre.1 + radius * angle.sin(),
            )
        })
        .collect()
}

/// `scene` as `camera` shows it in a view of `size` logical pixels, drawn at
/// `scale` physical pixels a logical one, with the orientation figure in
/// its inset.
pub fn project(scene: &Scene3d, camera: &Camera, size: Size, scale: f32) -> ProjectedScene {
    let into = camera.axes()[2];
    let screen = |point: Vec3| {
        let (x, y, depth) = camera.project(point, size);
        ((x * scale, y * scale), depth)
    };
    let lines = scene
        .lines
        .iter()
        .map(|line| ScreenLine {
            points: line.points.iter().map(|p| screen(*p).0).collect(),
            closed: line.closed,
            colour: line.colour,
            width: line.width * scale,
        })
        .collect();
    let faces = scene
        .faces
        .iter()
        .map(|face| {
            let corners = face.corners.map(|p| screen(p).0);
            let depth = face.corners.iter().map(|p| screen(*p).1).sum::<f64>() / 3.0;
            let light = face.normal.map_or(1.0, |normal| lambert(normal, into));
            let [r, g, b, a] = face.colour;
            let lit = |c: u8| (f64::from(c) * light).round().clamp(0.0, 255.0) as u8;
            ScreenFace {
                corners,
                depth,
                colour: [lit(r), lit(g), lit(b), a],
            }
        })
        .collect();
    let dots = scene
        .dots
        .iter()
        .map(|dot| {
            let (at, depth) = screen(dot.at);
            ScreenCapsule {
                a: at,
                b: at,
                radius: dot.radius * scale,
                depth,
                fill: dot.colour,
                outline: [0, 0, 0, 0],
            }
        })
        .collect();
    let inset = FigureInset::of(size);
    let [or, og, ob] = OUTLINE;
    let figure = inset
        .drawn(camera.axes())
        .into_iter()
        .map(|part| {
            let [r, g, b] = part.colour;
            ScreenCapsule {
                a: (part.a.0 * scale, part.a.1 * scale),
                b: (part.b.0 * scale, part.b.1 * scale),
                radius: part.radius * scale,
                depth: part.depth,
                fill: [r, g, b, 255],
                outline: [or, og, ob, 255],
            }
        })
        .collect();
    let [rr, rg, rb] = RING;
    let ring = ScreenLine {
        points: circle(
            (inset.centre.x * scale, inset.centre.y * scale),
            inset.radius * scale,
        ),
        closed: true,
        colour: [rr, rg, rb, 160],
        width: 2.0 * scale,
    };
    let labels = scene
        .labels
        .iter()
        .map(|(text, at)| {
            let (x, y, _) = camera.project(*at, size);
            ScreenLabel { text, at: (x, y) }
        })
        .collect();
    ProjectedScene {
        faces,
        lines,
        dots,
        figure,
        ring: Some(ring),
        labels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::scene3d::beams::{Field, FieldOutline, beam_3d};
    use crate::graphics::volume::tests::axial;

    fn inputs<'a>(meshes: &'a [Mesh]) -> SceneInputs<'a> {
        let volume = axial(&[(0.0, [0.0; 4]), (2.0, [0.0; 4])]);
        SceneInputs {
            volume: VolumeBox::of(&volume).unwrap(),
            plane: placement::slice_plane(&volume, 1),
            contours: Vec::new(),
            surfaces: meshes
                .iter()
                .map(|mesh| Surface {
                    mesh,
                    colour: [255, 0, 0],
                    alpha: SURFACE_ALPHA,
                })
                .collect(),
            beams: Vec::new(),
            field_outlines: false,
        }
    }

    #[test]
    fn the_layers_start_as_the_design_says() {
        let layers = Layers3d::default();
        assert!(layers.volume);
        assert!(!layers.surfaces, "Surfaces off by default");
        assert!(layers.beams_isocentre, "Beams & isocenter on by default");
        assert!(!layers.field_outlines, "Field outlines off by default");
        assert_eq!(layers.slab, Slab::default());
    }

    #[test]
    fn the_surface_level_is_the_choice_else_the_highest_shown() {
        let levels = [(105.0, false), (95.0, true), (80.0, true)];
        assert_eq!(surface_level(&levels, None), Some(95.0));
        assert_eq!(surface_level(&levels, Some(80.0)), Some(80.0));
        assert_eq!(
            surface_level(&levels, Some(50.0)),
            Some(95.0),
            "not a level"
        );
        assert_eq!(surface_level(&[(70.0, false)], None), Some(70.0));
        assert_eq!(surface_level(&[], Some(95.0)), None);
    }

    #[test]
    fn the_scene_draws_the_box_the_plane_and_the_surfaces() {
        let built = scene(&inputs(&[]));
        assert_eq!(
            built.lines.len(),
            13,
            "twelve edges and the plane's outline"
        );
        assert_eq!(built.lines[12].colour, [0xDB, 0x8F, 0xDB, 255]);
        assert!(built.lines[12].closed);
        assert_eq!(built.faces.len(), 2, "the plane, translucent");
        assert!(built.faces.iter().all(|f| f.colour[3] == PLANE_ALPHA));
        assert_eq!(built.labels[1].0, "L");
        let mesh = Mesh {
            triangles: vec![[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]],
            normals: vec![[0.0, 0.0, 1.0]],
        };
        let built = scene(&inputs(std::slice::from_ref(&mesh)));
        assert_eq!(built.faces.len(), 3);
        assert_eq!(built.faces[2].colour, [255, 0, 0, SURFACE_ALPHA]);
        assert_eq!(built.faces[2].normal, Some([0.0, 0.0, 1.0]));
    }

    #[test]
    fn beams_draw_their_axis_and_isocentre_and_outlines_only_when_on() {
        let mut beam = beam_3d(
            0,
            0,
            &crate::graphics::beam_geometry::beam_geometry(
                Default::default(),
                [0.0; 3],
                1000.0,
                Default::default(),
            ),
            Field {
                jaws: Some([-10.0, 10.0, -10.0, 10.0]),
                ..Field::default()
            },
            false,
        );
        let mut with = inputs(&[]);
        with.beams = vec![beam.clone()];
        let built = scene(&with);
        // The box, the plane, then the axis.
        assert_eq!(built.lines.len(), 14);
        assert_eq!(built.lines[13].colour, [0x5A, 0xD2, 0xF4, 255]);
        assert_eq!(built.dots.len(), 1);
        with.field_outlines = true;
        let built = scene(&with);
        assert_eq!(
            built.lines.len(),
            14 + 1 + 4,
            "the rectangle and its four edges"
        );
        // With an MLC, the aperture is drawn as its polygon alone: still
        // four lines from the source, however many corners it has.
        let device = crate::rt::plan::MlcDevice {
            kind: crate::rt::plan::MlcKind::X,
            boundaries: Some(vec![-20.0, -10.0, 0.0, 10.0, 20.0]),
        };
        let positions = [-10.0, -5.0, -5.0, -10.0, 10.0, 5.0, 5.0, 10.0];
        let shaped = beam_3d(
            0,
            0,
            &crate::graphics::beam_geometry::beam_geometry(
                Default::default(),
                [0.0; 3],
                1000.0,
                Default::default(),
            ),
            Field {
                jaws: Some([-50.0, 50.0, -60.0, 60.0]),
                positions: Some(&positions),
                device: Some(&device),
            },
            false,
        );
        let outline = shaped.outline.clone().expect("an outline");
        assert_eq!(outline.polygons[0].len(), 12, "a cross of twelve corners");
        with.beams = vec![shaped];
        let built = scene(&with);
        assert_eq!(
            built.lines.len(),
            14 + 1 + 4,
            "the aperture's polygon and four lines from the source"
        );
        assert_eq!(built.lines[14].points, outline.polygons[0]);
        assert!(built.lines[14].closed);
        let bounds = outline.bounds.expect("its bounds");
        for (line, corner) in built.lines[15..].iter().zip(bounds) {
            assert_eq!(line.points, vec![outline.source, corner]);
            assert_eq!(line.colour[3], EDGE_ALPHA);
        }
        // The selected beam stands out.
        beam.selected = true;
        beam.outline = None::<FieldOutline>;
        with.beams = vec![beam];
        let built = scene(&with);
        assert_eq!(built.lines[13].colour, [0xF2, 0xB3, 0x5B, 255]);
        assert_eq!(built.lines[13].width, SELECTED_BEAM_WIDTH);
        assert_eq!(built.lines.len(), 14, "no jaws: no outline");
    }

    #[test]
    fn projection_shades_faces_by_their_normal_and_places_the_figure() {
        let mesh = Mesh {
            triangles: vec![
                [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                [[0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            ],
            // Facing the viewer from the front, then side on.
            normals: vec![[0.0, -1.0, 0.0], [1.0, 0.0, 0.0]],
        };
        let built = scene(&inputs(std::slice::from_ref(&mesh)));
        let mut camera = Camera::new();
        let size = Size::new(300.0, 260.0);
        camera.fit(&inputs(&[]).volume, size);
        let shown = project(&built, &camera, size, 2.0);
        assert_eq!(shown.faces[2].colour, [255, 0, 0, SURFACE_ALPHA]);
        assert_eq!(shown.faces[3].colour[0], (255.0 * 0.35f64).round() as u8);
        // The plane is not shaded.
        assert_eq!(shown.faces[0].colour, [0xDB, 0x8F, 0xDB, PLANE_ALPHA]);
        // Drawn at twice the logical size: the centre at (300, 260).
        let (x, y, _) = camera.project(inputs(&[]).volume.centre(), size);
        assert_eq!((x * 2.0, y * 2.0), (300.0, 260.0));
        assert!(!shown.figure.is_empty());
        assert!(shown.ring.is_some());
        // Labels in logical pixels: L right of centre, R left.
        let label = |name: &str| shown.labels.iter().find(|l| l.text == name).unwrap().at;
        assert!(label("L").0 > 150.0 && label("R").0 < 150.0);
        assert!(label("H").1 < 130.0 && label("F").1 > 130.0);
    }
}
