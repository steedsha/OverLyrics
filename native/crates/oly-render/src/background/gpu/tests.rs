use super::*;


    #[test]
    fn half_floats_round_trip_through_the_reference_values() {
        assert_eq!(half_to_f32(0x0000), 0.0);
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xbc00), -1.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0x7bff), 65504.0);
        assert!(half_to_f32(0x7c00).is_infinite());
        assert!(half_to_f32(0x7e00).is_nan());
        // Smallest positive subnormal.
        assert_eq!(half_to_f32(0x0001), 5.960_464_5e-8);
    }

    #[test]
    fn the_parameter_block_is_a_multiple_of_sixteen_bytes() {
        assert_eq!(std::mem::size_of::<Params>(), PARAMS_BYTES);
        assert_eq!(PARAMS_BYTES % 16, 0);
    }

    #[test]
    fn the_parameter_block_puts_every_field_at_its_hlsl_offset() {
        let params = Params {
            layer: [1.0, 2.0, 3.0, 4.0],
            final_: [5.0, 6.0, 7.0, 8.0],
            final2: [9.0, 10.0, 11.0, 12.0],
            scrim: [13.0, 14.0, 15.0, 16.0],
            dir: [17.0, 18.0],
            sigma: 19.0,
            mesh: 20.0,
            swap: 21.0,
            alpha: 22.0,
            target: [23.0, 24.0],
        };
        let bytes = params.to_bytes();
        let read = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(read(0), 1.0);
        assert_eq!(read(12), 4.0);
        assert_eq!(read(16), 5.0);
        assert_eq!(read(48), 13.0);
        assert_eq!(read(60), 16.0);
        assert_eq!(read(64), 17.0);
        assert_eq!(read(72), 19.0);
        assert_eq!(read(76), 20.0);
        assert_eq!(read(80), 21.0);
        assert_eq!(read(84), 22.0);
        assert_eq!(read(88), 23.0);
        assert_eq!(read(92), 24.0);
    }

    #[test]
    fn the_mesh_grid_is_the_reference_table() {
        // Spot-check the entries that differ between FROM and TO, plus the
        // corners, against `shaders.ts`.
        assert_eq!(MESH_FROM[0], [-1.0, 1.0]);
        assert_eq!(MESH_FROM[7], [-0.347, 0.2322]);
        assert_eq!(MESH_TO[7], [-0.5126, 0.1216]);
        assert_eq!(MESH_FROM[13], [-0.6, 0.2]);
        assert_eq!(MESH_TO[13], [-0.7012, 0.0426]);
        assert_eq!(MESH_FROM[14], [-0.2, 0.2]);
        assert_eq!(MESH_TO[14], [-0.2, -0.0126]);
        assert_eq!(MESH_FROM[15], [0.2, 0.0194]);
        assert_eq!(MESH_TO[15], [0.3932, -0.032]);
        assert_eq!(MESH_FROM[16], [0.3148, 0.0194]);
        assert_eq!(MESH_TO[16], [0.6278, 0.1044]);
        assert_eq!(MESH_FROM[19], [-0.2458, 0.1232]);
        assert_eq!(MESH_TO[19], [-0.5126, -0.217]);
        assert_eq!(MESH_FROM[20], [0.283, -0.1894]);
        assert_eq!(MESH_TO[20], [0.2828, -0.1512]);
        assert_eq!(MESH_FROM[35], [1.0, -1.0]);
        assert_eq!(MESH_TO[35], [1.0, -1.0]);
    }
