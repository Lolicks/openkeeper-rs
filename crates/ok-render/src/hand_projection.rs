//! Java KeeperHandState orthographic projection in D3D9 screen coordinates.

#[derive(Clone, Copy, Debug)]
pub(crate) struct HandProjection {
    cursor: [f32; 2],
    /// A rotation times a uniform scale, row-major.
    rotation_scale: [[f32; 3]; 3],
    camera_distance: f32,
    near: f32,
    inverse_depth_range: f32,
}

impl HandProjection {
    pub(crate) fn new(
        cursor: [f32; 2],
        quaternion: [f32; 4],
        scale: f32,
        camera_distance: f32,
        near: f32,
        far: f32,
    ) -> Self {
        let [x, y, z, w] = quaternion;
        let x2 = x + x;
        let y2 = y + y;
        let z2 = z + z;
        let rotation_scale = [
            [1.0 - y*y2 - z*z2, x*y2 - w*z2, x*z2 + w*y2],
            [x*y2 + w*z2, 1.0 - x*x2 - z*z2, y*z2 - w*x2],
            [x*z2 - w*y2, y*z2 + w*x2, 1.0 - x*x2 - y*y2],
        ].map(|row| row.map(|component| component * scale));
        Self { cursor, rotation_scale, camera_distance, near, inverse_depth_range: (far-near).recip() }
    }

    /// Project one Y-up KMF point. D3DFVF_XYZRHW uses these pixel/depth
    /// coordinates directly, with rhw = 1 for a parallel camera.
    pub(crate) fn project(self, [x,y,z]: [f32; 3]) -> [f32; 3] {
        let [x,y,z] = self.rotation_scale.map(|r| r[0]*x + r[1]*y + r[2]*z);
        [
            self.cursor[0] + x,
            self.cursor[1] - y,
            (self.camera_distance - z - self.near) * self.inverse_depth_range,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(cursor: [f32; 2]) -> HandProjection {
        let half = -std::f32::consts::FRAC_PI_4 / 2.0;
        let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
        let q = [-half.sin() * inv_sqrt2, half.sin() * inv_sqrt2, 0.0, half.cos()];
        HandProjection::new(cursor, q, 500.0, 10_000.0, 1.0, 20_000.0)
    }

    #[test]
    fn origin_is_finger_hotspot_at_both_window_sizes() {
        for center in [[512.0, 384.0], [683.0, 384.0]] {
            let origin = fixture(center).project([0.0; 3]);
            assert_eq!(&origin[..2], &center);
            assert!((origin[2] - 9999.0 / 19999.0).abs() < 1e-7);
        }
    }

    #[test]
    fn rotation_projects_y_up_as_screen_y_down_and_positive_z_toward_camera() {
        let projection = fixture([512.0, 384.0]);
        let origin = projection.project([0.0; 3]);
        let basis_x = projection.project([1.0, 0.0, 0.0]);
        let basis_y = projection.project([0.0, 1.0, 0.0]);
        let basis_z = projection.project([0.0, 0.0, 1.0]);
        assert!((basis_x[0] - (512.0 + 426.7767)).abs() < 1e-3);
        assert!((basis_y[1] - (384.0 - 426.7767)).abs() < 1e-3);
        assert!((basis_z[0] - 262.0).abs() < 1e-3);
        assert!((basis_z[1] - 634.0).abs() < 1e-3);
        assert!(basis_z[2] < origin[2]);
    }

    #[test]
    fn mouse_motion_translates_same_pose_without_changing_depth() {
        let point = [0.16, 0.03, -0.25];
        let first = fixture([40.0, 300.0]).project(point);
        let second = fixture([80.0, 200.0]).project(point);
        assert!((second[0] - first[0] - 40.0).abs() < 1e-4);
        assert!((second[1] - first[1] + 100.0).abs() < 1e-4);
        assert_eq!(first[2], second[2]);
    }

    #[test]
    fn depth_endpoints_match_left_handed_d3d_clip_range() {
        let straight = HandProjection::new([0.0; 2], [0.0, 0.0, 0.0, 1.0], 1.0,
                                           10_000.0, 1.0, 20_000.0);
        assert_eq!(straight.project([0.0, 0.0, 9999.0])[2], 0.0);
        assert!((straight.project([0.0, 0.0, -10_000.0])[2] - 1.0).abs() < 1e-6);
    }
}
