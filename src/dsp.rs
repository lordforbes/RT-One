//! Traitement audio VST (MasterMe / Stereo Tools) : configuration mutuellement exclusive
//! (un seul plugin actif à la fois) et instance unique du plugin, branchée sur le bus webcast. L'hôte VST3 lui-même est dans `vst.rs`.

use crate::guard::Whole;
use crate::vst::{self, Plugin, Processor};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

/// Quel emplacement VST est actif (un seul à la fois).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DspSlot {
    #[default]
    None,
    /// MasterMe. L'ancien nom reste : il est écrit dans les réglages enregistrés.
    MasterMix,
    StereoTools,
}

impl DspSlot {
    pub fn label(&self) -> &'static str {
        match self {
            DspSlot::None => t!("Aucun (désactivé)"),
            DspSlot::MasterMix => "MasterMe",
            DspSlot::StereoTools => "Stereo Tools",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct VstPluginCfg {
    pub name: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct DspCfg {
    /// Un seul VST actif à la fois (`None`, `MasterMix`, ou `StereoTools`).
    pub active: DspSlot,
    pub master_mix: VstPluginCfg,
    pub stereo_tools: VstPluginCfg,
    /// Activer le traitement sur la sortie pré-écoute (signal final).
    pub apply_monitor: bool,
}

impl Default for DspCfg {
    fn default() -> Self {
        DspCfg {
            active: DspSlot::None,
            master_mix: VstPluginCfg { name: "MasterMe".into(), path: String::new() },
            stereo_tools: VstPluginCfg { name: "Stereo Tools".into(), path: String::new() },
            apply_monitor: true,
        }
    }
}

impl DspCfg {
    /// Plugin actuellement actif et son chemin, ou `None` si désactivé / vide.
    pub fn active_plugin(&self) -> Option<(Plugin, String)> {
        let (plugin, path) = match self.active {
            DspSlot::None => return None,
            DspSlot::MasterMix => (Plugin::MasterMe, self.master_mix.path.trim()),
            DspSlot::StereoTools => (Plugin::StereoTool, self.stereo_tools.path.trim()),
        };
        (!path.is_empty()).then(|| (plugin, path.to_string()))
    }
}

/// Plugin voulu sur le bus webcast, et son état : modifiable à tout moment, sans rien couper.
#[derive(Default)]
pub struct VstSlot {
    want: Mutex<Option<(Plugin, String)>>,
    status: Mutex<String>,
}

impl VstSlot {
    pub fn set(&self, plugin: Option<(Plugin, String)>) {
        *self.want.whole() = plugin;
    }
    pub fn status(&self) -> String {
        self.status.whole().clone()
    }
}

/// Côté tâche audio du bus : suit le `VstSlot` et traite les échantillons. Pendant le chargement
/// d'un plugin (ou s'il est refusé), il n'y a pas de version traitée.
pub struct VstChain {
    slot: Arc<VstSlot>,
    rate: u32,
    current: Option<(Plugin, String)>,
    loading: Option<Receiver<Result<Processor, String>>>,
    plug: Option<Processor>,
    #[cfg(test)]
    fake: Option<fn(&[i16]) -> Vec<i16>>,
}

impl VstChain {
    pub fn new(slot: Arc<VstSlot>, rate: u32) -> Self {
        VstChain {
            slot,
            rate,
            current: None,
            loading: None,
            plug: None,
            #[cfg(test)]
            fake: None,
        }
    }

    #[cfg(test)]
    pub fn fake(f: fn(&[i16]) -> Vec<i16>) -> Self {
        VstChain { fake: Some(f), ..VstChain::new(Default::default(), 48_000) }
    }

    /// Charge, remplace ou retire le plugin selon les réglages.
    pub fn follow(&mut self) {
        let want = self.slot.want.whole().clone();
        if want != self.current {
            self.plug = None;
            self.loading = want.as_ref().map(|(plugin, path)| vst::load(*plugin, path, self.rate));
            self.say(if want.is_some() { t!("VST : chargement…").into() } else { String::new() });
            self.current = want;
        }
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(p)) => {
                    self.say(tf!("VST actif : {}", p.name));
                    self.plug = Some(p);
                    self.loading = None;
                }
                Ok(Err(e)) => {
                    crate::logger::log("ERROR", &format!("VST ignoré : {e}"));
                    self.say(tf!("VST ignoré : {e}"));
                    self.loading = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.say(t!("VST ignoré : hôte indisponible").into());
                    self.loading = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// Version traitée du son, si une sortie la demande. Le plugin tourne aussi quand sa fenêtre
    /// est ouverte, pour que ses indicateurs bougent.
    pub fn process(&self, samples: &[i16], channels: u16, wanted: bool) -> Option<Vec<i16>> {
        #[cfg(test)]
        if let Some(f) = self.fake {
            return wanted.then(|| f(samples));
        }
        let p = self.plug.as_ref().filter(|p| wanted || p.watched())?;
        let mut v = samples.to_vec();
        p.process_i16(&mut v, channels);
        Some(v)
    }

    fn say(&self, s: String) {
        *self.slot.status.whole() = s;
    }
}
