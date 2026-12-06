//! Sounds that a Roblox place's scripts play (Sound:Play, Looped, Volume...), played through the
//! engine. Scripts ask through `World::sounds`; what finishes comes back in `World::sounds_ended`.
use std::collections::HashMap;
use std::path::Path;

use wrath_game_engine::{Engine, PlaySettings, PlayingId, SoundId};

use crate::scene::EntityId;
use crate::scripting::{Level, Log, SoundCmd, World};

#[derive(Default)]
pub struct Sounds {
    /// Content id -> the loaded sound (None: there's no file for it, or it couldn't be read).
    loaded: HashMap<String, Option<SoundId>>,
    /// Sound objects playing now.
    playing: HashMap<EntityId, Playing>,
    /// Sound files scripts played (`play_sound`) since the last stop: they aren't kept track of
    /// one by one, so stopping play stops every sound.
    played_files: bool,
}

struct Playing {
    id: PlayingId,
    volume: f32,
    /// The part it's heard from, and its full-volume and furthest distances; None: everywhere.
    from: Option<(EntityId, f32, f32)>,
    /// What the volume is set to now (after distance).
    heard: f32,
}

/// How loud a sound in a part is at a distance: Roblox's inverse roll-off.
fn rolloff(distance: f32, near: f32, far: f32) -> f32 {
    if distance >= far {
        0.0
    } else if distance <= near.max(0.01) {
        1.0
    } else {
        near.max(0.01) / distance
    }
}

impl Sounds {
    /// Does what scripts asked this frame, and tells them what finished.
    pub fn update(&mut self, engine: &mut Engine, world: &mut World) {
        for cmd in std::mem::take(&mut world.sounds) {
            match cmd {
                SoundCmd::Play { entity, content, volume, speed, looped, from, rolloff: (near, far) } => {
                    if let Some(old) = self.playing.remove(&entity) {
                        engine.stop_playing(old.id);
                    }
                    let first = !self.loaded.contains_key(&content);
                    let Some(sound) = self.load(engine, &world.project, &content) else {
                        if first && !content.is_empty() {
                            let text = format!("The sound {content} isn't in the project (import the place again with the Roblox API key to get it)");
                            world.logs.push(Log { level: Level::Warning, text });
                        }
                        continue;
                    };
                    //a sound in a part (or attachment) is heard from there
                    let part = world.scene.get(entity).and_then(|e| e.parent).filter(|&p| {
                        world.scene.get(p).is_some_and(|p| p.shape != crate::scene::Shape::None || p.roblox.as_ref().is_some_and(|r| r.class == "Attachment"))
                    });
                    let from_part = part.map(|p| (p, near, far));
                    let heard = volume * from_part.map_or(1.0, |f| Self::gain_at(world, f));
                    if std::env::var_os("WRATH_TEST").is_some() {
                        eprintln!("[sound] play {content} volume {volume} heard {heard} speed {speed} looped {looped}");
                    }
                    if let Some(id) = engine.play_sound_with(sound, PlaySettings { volume: heard, speed, looped, from }) {
                        self.playing.insert(entity, Playing { id, volume, from: from_part, heard });
                    }
                }
                SoundCmd::PlayFile { path, volume } => {
                    let key = format!("file:{path}");
                    let sound = match self.loaded.get(&key) {
                        Some(done) => *done,
                        None => {
                            let full = world.project.join(&path);
                            let sound = engine.load_sound(&full.to_string_lossy());
                            if let Err(e) = &sound {
                                world.logs.push(Log { level: Level::Warning, text: format!("Couldn't play {path}: {e}") });
                            }
                            let sound = sound.ok();
                            self.loaded.insert(key, sound);
                            sound
                        }
                    };
                    if let Some(sound) = sound {
                        engine.play_sound_with(sound, PlaySettings { volume, ..Default::default() });
                        self.played_files = true;
                    }
                }
                SoundCmd::Stop(entity) => {
                    if let Some(old) = self.playing.remove(&entity) {
                        engine.stop_playing(old.id);
                    }
                }
                SoundCmd::Set { entity, volume, speed } => {
                    if let Some(p) = self.playing.get_mut(&entity) {
                        p.volume = volume;
                        p.heard = -1.0; //set again below
                        engine.set_playing_speed(p.id, speed);
                    }
                }
            }
        }
        //closer or further from the camera
        for p in self.playing.values_mut() {
            let gain = p.from.map_or(1.0, |f| Self::gain_at(world, f));
            let heard = p.volume * gain;
            if (heard - p.heard).abs() > 0.005 {
                engine.set_playing_volume(p.id, heard);
                p.heard = heard;
            }
        }
        let ended: Vec<EntityId> = self.playing.iter().filter(|(_, p)| !engine.is_playing(p.id)).map(|(e, _)| *e).collect();
        for entity in ended {
            self.playing.remove(&entity);
            world.sounds_ended.push(entity);
        }
    }

    fn gain_at(world: &World, (part, near, far): (EntityId, f32, f32)) -> f32 {
        let at = world.scene.world_matrix(part).w_axis.truncate();
        rolloff(at.distance(world.camera.position), near, far)
    }

    pub fn stop_all(&mut self, engine: &mut Engine) {
        //a sound that wasn't there may have been added before the next Play
        self.loaded.retain(|_, sound| sound.is_some());
        if !self.playing.is_empty() || self.played_files {
            engine.stop_all_sounds();
            self.playing.clear();
            self.played_files = false;
        }
    }

    fn load(&mut self, engine: &mut Engine, project: &Path, content: &str) -> Option<SoundId> {
        if let Some(done) = self.loaded.get(content) {
            return *done;
        }
        let sound = file_for(project, content).and_then(|path| engine.load_sound(&path.to_string_lossy()).ok());
        self.loaded.insert(content.to_string(), sound);
        sound
    }
}

/// The project's copy of a Roblox sound (imported into Roblox/Sounds), if there is one.
fn file_for(project: &Path, content: &str) -> Option<std::path::PathBuf> {
    let content = content.trim();
    if let Some(builtin) = content.strip_prefix("rbxasset://") {
        let path = project.join("Roblox/Sounds/builtin").join(builtin.replace(['/', '\\'], "_"));
        return path.exists().then_some(path);
    }
    let digits: String = content.rsplit(|c: char| !c.is_ascii_digit()).find(|s| !s.is_empty())?.to_string();
    ["ogg", "mp3", "wav"].iter().map(|ext| project.join(format!("Roblox/Sounds/{digits}.{ext}"))).find(|p| p.exists())
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_files() {
        let dir = std::env::temp_dir().join(format!("wrath-sounds-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Roblox/Sounds")).unwrap();
        std::fs::write(dir.join("Roblox/Sounds/42.ogg"), b"OggS").unwrap();
        assert!(super::file_for(&dir, "rbxassetid://42").is_some());
        assert!(super::file_for(&dir, "http://www.roblox.com/asset/?id=42").is_some());
        assert!(super::file_for(&dir, "rbxassetid://43").is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}
