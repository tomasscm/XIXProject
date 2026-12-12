//! The interactive hex map: projection, pan/zoom and picking.

use eframe::egui::{self, Color32, Mesh, Pos2, Rect, Sense, Shape, Stroke};
use xix_core::h3o::LatLng;
use xix_core::{AlbersEqualArea, CellIdx, Grid};

/// Cached map geometry plus the current camera.
///
/// Cell polygons are projected to flat kilometers once, when the map is
/// created. Each frame only converts kilometers to screen points, which is a
/// multiply and an add per vertex.
pub struct MapView {
    projection: AlbersEqualArea,
    /// All cell vertices in km (x east, y north), flattened. Cell `i` owns
    /// `vertices[offsets[i]..offsets[i + 1]]`, like the grid's adjacency.
    vertices: Vec<Pos2>,
    offsets: Vec<usize>,
    centers: Vec<Pos2>,
    /// Typical distance from a cell's center to its corners, in km.
    cell_radius_km: f32,
    /// Bounding box of the whole map in km.
    bounds: Rect,
    /// Border segments in km (e.g. between states), drawn over the cells.
    borders: Vec<[Pos2; 2]>,
    /// Camera: the km coordinate at the middle of the screen, and the zoom.
    center: Pos2,
    km_per_point: f32,
    needs_fit: bool,
}

/// What happened on the map this frame.
pub struct MapResponse {
    pub response: egui::Response,
    pub hovered: Option<CellIdx>,
    pub clicked: Option<CellIdx>,
}

impl MapView {
    pub fn new(grid: &Grid, projection: AlbersEqualArea) -> Self {
        let project = |ll: LatLng| {
            let (x, y) = projection.project(ll.lat(), ll.lng());
            Pos2::new(x as f32, y as f32)
        };

        let mut vertices = Vec::with_capacity(grid.len() * 6);
        let mut offsets = Vec::with_capacity(grid.len() + 1);
        let mut centers = Vec::with_capacity(grid.len());
        let mut bounds = Rect::NOTHING;
        offsets.push(0);
        for i in grid.indices() {
            for &ll in grid.boundary(i).iter() {
                let p = project(ll);
                bounds.extend_with(p);
                vertices.push(p);
            }
            offsets.push(vertices.len());
            centers.push(project(grid.center(i)));
        }

        // A regular hexagon of area A has circumradius sqrt(2A / (3√3)).
        let mean_area = grid.total_area_km2() / grid.len().max(1) as f64;
        let cell_radius_km = (2.0 * mean_area / (3.0 * 3f64.sqrt())).sqrt() as f32;

        Self {
            projection,
            vertices,
            offsets,
            centers,
            cell_radius_km,
            bounds,
            borders: Vec::new(),
            center: bounds.center(),
            km_per_point: 1.0,
            needs_fit: true,
        }
    }

    /// Sets the borders to draw: every cell edge whose two sides have
    /// different groups. `group` gives a cell's group (e.g. its state); cells
    /// without one are left out.
    pub fn set_borders<G: PartialEq>(&mut self, grid: &Grid, group: impl Fn(CellIdx) -> Option<G>) {
        let project = |ll: LatLng| {
            let (x, y) = self.projection.project(ll.lat(), ll.lng());
            Pos2::new(x as f32, y as f32)
        };
        let mut borders = Vec::new();
        for a in grid.indices() {
            let Some(ga) = group(a) else { continue };
            // `b > a`: each shared edge once.
            for &b in grid.neighbors(a).iter().filter(|&&b| b > a) {
                if group(b).is_some_and(|gb| gb == ga) {
                    continue;
                }
                // The directed edge between two neighbors knows its own
                // endpoints (sometimes with a bend: more than two points).
                let Some(edge) = grid.h3(a).edge(grid.h3(b)) else {
                    continue;
                };
                let points: Vec<Pos2> = edge.boundary().iter().map(|&ll| project(ll)).collect();
                borders.extend(points.windows(2).map(|w| [w[0], w[1]]));
            }
        }
        self.borders = borders;
    }

    /// Re-centers the camera on the whole map at the next frame.
    pub fn reset_view(&mut self) {
        self.needs_fit = true;
    }

    fn fit(&mut self, screen: Rect) {
        self.center = self.bounds.center();
        let sx = self.bounds.width() / screen.width().max(1.0);
        let sy = self.bounds.height() / screen.height().max(1.0);
        self.km_per_point = sx.max(sy) * 1.05;
    }

    fn to_screen(&self, screen: Rect, km: Pos2) -> Pos2 {
        let d = (km - self.center) / self.km_per_point;
        // Screen y grows downward; map y grows northward.
        Pos2::new(screen.center().x + d.x, screen.center().y - d.y)
    }

    fn to_km(&self, screen: Rect, point: Pos2) -> Pos2 {
        let d = point - screen.center();
        Pos2::new(
            self.center.x + d.x * self.km_per_point,
            self.center.y - d.y * self.km_per_point,
        )
    }

    /// The cell under a screen point: undo the camera, undo the projection,
    /// then ask H3 which cell contains that latitude/longitude.
    fn cell_at(&self, grid: &Grid, screen: Rect, point: Pos2) -> Option<CellIdx> {
        let km = self.to_km(screen, point);
        let (lat, lng) = self
            .projection
            .unproject(f64::from(km.x), f64::from(km.y))?;
        grid.locate(LatLng::new(lat, lng).ok()?)
    }

    fn cell_screen_polygon(&self, screen: Rect, idx: CellIdx) -> Vec<Pos2> {
        let i = idx.index();
        self.vertices[self.offsets[i]..self.offsets[i + 1]]
            .iter()
            .map(|&v| self.to_screen(screen, v))
            .collect()
    }

    /// Draws the map filling the available space.
    ///
    /// `fill` gives each cell's color; the borders from [`MapView::set_borders`]
    /// are drawn with `border_stroke` (`Stroke::NONE` hides them); `outlines`
    /// are drawn on top (hovered and selected cells).
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        grid: &Grid,
        fill: impl Fn(CellIdx) -> Color32,
        border_stroke: Stroke,
        outlines: &[(CellIdx, Stroke)],
    ) -> MapResponse {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let screen = response.rect;
        if self.needs_fit {
            self.fit(screen);
            self.needs_fit = false;
        }

        // Pan by dragging.
        if response.dragged() {
            let d = response.drag_delta();
            self.center.x -= d.x * self.km_per_point;
            self.center.y += d.y * self.km_per_point;
        }

        // Zoom with the scroll wheel (or pinch), keeping the point under the
        // cursor fixed.
        if let Some(pointer) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            let factor = pinch * (scroll / 300.0).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let before = self.to_km(screen, pointer);
                self.km_per_point = (self.km_per_point / factor).clamp(0.02, 50.0);
                let after = self.to_km(screen, pointer);
                self.center += before - after;
            }
        }

        // Fill every visible cell. Each hexagon becomes a fan of triangles
        // around its center, all in one mesh, so the GPU gets a single draw call.
        let radius_pt = self.cell_radius_km / self.km_per_point;
        let visible = screen.expand(radius_pt + 2.0);
        // When cells are big enough, leave a thin gap of background between them.
        let gap_pt = if radius_pt > 8.0 { 0.75 } else { 0.0 };

        let mut mesh = Mesh::default();
        mesh.reserve_vertices(self.vertices.len() + self.centers.len());
        mesh.reserve_triangles(self.vertices.len());
        for idx in grid.indices() {
            let i = idx.index();
            let c = self.to_screen(screen, self.centers[i]);
            if !visible.contains(c) {
                continue;
            }
            let color = fill(idx);
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(c, color);
            let corners = &self.vertices[self.offsets[i]..self.offsets[i + 1]];
            for &v in corners {
                let p = self.to_screen(screen, v);
                let d = p - c;
                let shrink = 1.0 - gap_pt / d.length().max(1e-3);
                mesh.colored_vertex(c + d * shrink, color);
            }
            let n = corners.len() as u32;
            for k in 0..n {
                mesh.add_triangle(base, base + 1 + k, base + 1 + (k + 1) % n);
            }
        }
        painter.add(Shape::mesh(mesh));

        if !border_stroke.is_empty() {
            for &[a, b] in &self.borders {
                let (a, b) = (self.to_screen(screen, a), self.to_screen(screen, b));
                if visible.contains(a) || visible.contains(b) {
                    painter.line_segment([a, b], border_stroke);
                }
            }
        }

        for &(idx, stroke) in outlines {
            painter.add(Shape::closed_line(
                self.cell_screen_polygon(screen, idx),
                stroke,
            ));
        }

        let hovered = response
            .hover_pos()
            .and_then(|p| self.cell_at(grid, screen, p));
        let clicked = if response.clicked() {
            response
                .interact_pointer_pos()
                .and_then(|p| self.cell_at(grid, screen, p))
        } else {
            None
        };

        MapResponse {
            response,
            hovered,
            clicked,
        }
    }
}
