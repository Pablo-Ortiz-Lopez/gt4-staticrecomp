//! Reading the game's own data from its disc image: the volume ([`vol`]), the spec database ([`specdb`]), compiled
//! scripts ([`adc`]) and text resources ([`rtext`]). [`crate::gamedata`] puts together what the editor needs.

pub mod adc;
pub mod rtext;
pub mod specdb;
pub mod vol;
