//! threers' H.264 and HEVC decoders and what they share, as vendored.

// The decoders follow the specifications' own notation: loops over an index
// that addresses several parallel arrays at once (`bs[dir][e][s]`, the two
// reference lists, the 16 4×4 blocks). Iterator chains would hide that
// correspondence for no gain.

pub mod bits;
pub mod cabac;
pub mod h264;
pub mod hevc;
pub mod jobs;
pub mod picture;

pub use picture::{ChromaFormat, ColorInfo, DecodedFrame, Matrix, Plane};
