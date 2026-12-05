//! Wire formats; no host or terminal required.
mod base64;
pub mod graphics;
pub mod response;
pub mod sixel;

#[cfg(test)]
mod sixel_properties;
#[cfg(test)]
mod wire_properties;
