// The light grid as the pass that fills it and the passes that read it
// share it: the picture cut into tiles of LIGHT_TILE_PIXELS pixels, each
// cut into LIGHT_GRID_SLICES slices of depth, the first ending where the
// frame says, each of the next deeper than the one before by the same
// ratio, the last without end. The rules are those of `light_grid.rs`,
// where they are tested. The file that includes this one declares `frame`.

// The number of tiles of the grid across and down the picture.
uint2 light_grid_tiles()
{
    return (uint2(frame.target_width, frame.target_height) + LIGHT_TILE_PIXELS - 1) / LIGHT_TILE_PIXELS;
}

// The slice of the grid at a depth ahead of the camera, in metres, as
// `light_grid::slice_of_depth`.
uint light_slice(float depth)
{
    float first_end = frame.light_grid.x;
    if (depth < first_end)
    {
        return 0;
    }
    float steps = floor(log(depth / first_end) * frame.light_grid.y);
    return min(1 + uint(steps), LIGHT_GRID_SLICES - 1);
}

// The depth ahead of the camera at which a slice starts, in metres, as
// `light_grid::slice_depths`.
float light_slice_start(uint slice)
{
    return slice == 0 ? 0.0 : frame.light_grid.x * exp(float(slice - 1) / frame.light_grid.y);
}

// The place of a cell among the cells: row by row, then slice by slice.
uint light_cell(uint2 tile, uint slice)
{
    uint2 tiles = light_grid_tiles();
    return (slice * tiles.y + tile.y) * tiles.x + tile.x;
}

// The place of the first word of the cell that holds a pixel of the
// picture, at a depth ahead of the camera, in metres.
uint light_cell_start(float2 pixel, float depth)
{
    uint2 tile = min(uint2(pixel) / LIGHT_TILE_PIXELS, light_grid_tiles() - 1);
    return light_cell(tile, light_slice(depth)) * LIGHT_CELL_WORDS;
}
