//! Base de démonstration : chansons, clients et spots fictifs (aucun fichier réel).

use crate::model::*;

const ARTISTS: [&str; 30] = [
    "Les Néons", "Clara Vent", "Nordic Avenue", "Sable Rouge", "Marco Lune", "The Paper Kites Club",
    "Lou Saphir", "Électrique 82", "Jade Orion", "Midnight Harbor", "Les Fils du Sud", "Nina Coral",
    "Velvet Engine", "Hugo Brasier", "Sunset Parade", "Mila Torrent", "Atlas Groove", "Anaïs Delta",
    "Blue Comet", "Les Marées", "Oscar Prisme", "Golden Static", "Rita Mistral", "Northern Bloom",
    "Sacha Volta", "Kiko Ramirez", "Laura Nova", "Brass Republic", "Zéphyr", "Ivory Lane",
];

const TITLES: [&str; 40] = [
    "Minuit sur la côte", "Electric Summer", "Les jours heureux", "Dance All Night", "Sous la pluie",
    "Golden Hour", "On s'envole", "Neon Lights", "Comme avant", "Higher Ground", "La belle saison",
    "Runaway Heart", "Tout recommencer", "Paper Planes", "Le grand bleu", "Moonlight Drive",
    "Mes souvenirs", "Starlight", "Danser encore", "City of Dreams", "L'été indien", "Wild & Free",
    "Retour à Paris", "Sugar Rush", "Plus loin", "Blue Horizon", "Ma liberté", "Fire in the Sky",
    "Les heures bleues", "Ocean Drive", "Jamais sans toi", "Hold On", "Coeur de pierre",
    "Brighter Days", "Mademoiselle", "Feel the Beat", "Au bout du monde", "Velvet Night",
    "Rendez-vous", "Satellite",
];

pub fn demo_database() -> Database {
    let mut db = Database::default();
    let mut rng = Rng(0x5eed_1234_abcd);
    let cats = ["Hits", "Récurrent", "Gold", "Nouveauté", "Découverte"];
    let genres = ["Pop", "Rock", "Dance", "Groove/RnB", "Slow", "Electro", "Variété", "Club", "Funk", "Disco"];
    let styles = ["Pop rock", "Synthpop", "House", "Soul", "Ballade", "Nu-disco", "Chanson", "Indie", ""];
    let langs = ["Français", "Anglais", "Anglais", "Français", "Espagnol", "Italien"];
    for i in 0..96usize {
        let artist = ARTISTS[(i * 7 + i / 5) % ARTISTS.len()];
        let title = TITLES[(i * 11 + 3) % TITLES.len()];
        let id = db.new_id();
        let year = 1968 + (rng.range(58) as i32);
        let duration = 170.0 + rng.range(160) as f64 + (rng.range(100) as f64) / 100.0;
        let intro = if rng.range(10) < 8 { 2.0 + rng.range(40) as f64 } else { 0.0 };
        let outro_len = if rng.range(10) < 3 { 2.0 + rng.range(9) as f64 } else { 0.0 };
        let start = (rng.range(80) as f64) / 100.0;
        let end = duration - (rng.range(150) as f64) / 100.0;
        let ref_in = if rng.range(3) == 0 { start + intro + 20.0 + rng.range(30) as f64 } else { 0.0 };
        let ref_out = if ref_in > 0.0 { ref_in + 15.0 + rng.range(10) as f64 } else { 0.0 };
        let fade = if rng.range(10) < 3 { [2.0, 2.1, 2.5, 2.6, 2.7, 6.9][rng.range(6)] } else { 0.0 };
        let path = format!("D:\\Musique\\Station\\{:02}. {} - {}.mp3", (i % 9) + 1, artist, title);
        let s = Song {
            id,
            artist: artist.into(),
            title: title.into(),
            album: format!("{} (Album)", title),
            path,
            category: cats[rng.range(cats.len())].into(),
            genre: genres[rng.range(genres.len())].into(),
            style: styles[rng.range(styles.len())].into(),
            genre3: String::new(),
            language: langs[rng.range(langs.len())].into(),
            year,
            rating: 1 + rng.range(10) as u8,
            weight: rng.range(11) as u8,
            bpm: 80.0 + rng.range(60) as f32,
            marks: Marks {
                start,
                intro: if intro > 0.0 { start + intro } else { 0.0 },
                refrain_in: ref_in,
                refrain_out: ref_out,
                outro: if outro_len > 0.0 { end - outro_len } else { 0.0 },
                end,
                ..Default::default()
            },
            duration,
            fade_out: fade,
            active_from: format!("20{:02}-{:02}-{:02}", 10 + rng.range(15), 1 + rng.range(12), 1 + rng.range(28)),
            hitlist: rng.range(6) == 0,
            ..Default::default()
        };
        db.songs.push(s);
    }
    // jingles
    for (n, d) in [("Jingle Station 5s", 5.0), ("Jingle Matin", 7.0), ("Jingle Soirée", 6.0), ("Sweeper Musique Non-Stop", 4.0)] {
        let id = db.new_id();
        db.songs.push(Song {
            id,
            artist: "RT One".into(),
            title: n.into(),
            path: format!("D:\\Jingles\\{}.wav", n),
            category: "Jingle".into(),
            genre: "Jingle".into(),
            language: "Instrumental".into(),
            year: 0,
            marks: Marks { start: 0.0, intro: 0.0, refrain_in: 0.0, refrain_out: 0.0, outro: 0.0, end: d, fade_in: 0.0 },
            duration: d,
            weight: 5,
            ..Default::default()
        });
    }

    // Clients et spots
    let clients = [
        ("Boulangerie du Marché", "12 rue du Four", "01 23 45 67 89"),
        ("Garage Central", "Zone artisanale Nord", "01 98 76 54 32"),
        ("Agence Horizon Voyages", "3 place de la Gare", "01 11 22 33 44"),
        ("Salle de sport Énergie", "45 avenue des Sports", "01 55 66 77 88"),
        ("Festival d'été", "Mairie", "01 00 00 00 00"),
    ];
    let mut client_ids = vec![];
    for (n, a, p) in clients {
        let id = db.new_id();
        client_ids.push(id);
        db.clients.push(Client { id, name: n.into(), address: a.into(), phone: p.into(), ..Default::default() });
    }
    let spots = [
        (0, "Pain du dimanche 20s", 20.0),
        (0, "Galette des rois 30s", 30.0),
        (1, "Révision hiver 25s", 25.0),
        (1, "Pneus neige 20s", 20.0),
        (2, "Soleil d'hiver 30s", 30.0),
        (3, "Inscriptions janvier 25s", 25.0),
        (4, "Annonce festival 48s", 48.0),
    ];
    let mut spot_ids = vec![];
    for (c, t, d) in spots {
        let id = db.new_id();
        spot_ids.push(id);
        db.spots.push(Spot {
            id,
            client_id: client_ids[c],
            title: t.into(),
            path: format!("D:\\Pub\\{}.mp3", t),
            duration: d,
            start_date: "2026-12-01".into(),
            end_date: "2027-01-31".into(),
            max_per_day: 12,
            ..Default::default()
        });
    }
    // séquences publicitaires tous les quarts d'heure
    for q in 0..96u32 {
        let id = db.new_id();
        let a = spot_ids[(q as usize) % spot_ids.len()];
        let b = spot_ids[(q as usize + 2) % spot_ids.len()];
        let c = spot_ids[(q as usize + 4) % spot_ids.len()];
        db.sequences.push(Sequence {
            id,
            time: (q + 1) % 96 * 900,
            title: "PUBLICITÉ".into(),
            comment: "PUBLICITÉ".into(),
            spot_ids: vec![a, b, c],
            jingle_before: "Jingle Pub Début".into(),
            jingle_after: "Jingle Pub Fin".into(),
            ..Default::default()
        });
    }
    db.sequences.sort_by_key(|s| s.time);

    // playlists à horaire fixe
    let plist = |db: &mut Database, title: &str, comment: &str, minute: u32, n: usize, offset: usize| {
        let id = db.new_id();
        let mut items = vec![];
        for k in 0..n {
            let s = db.songs[(offset + k * 5) % 90].clone();
            let uid = db.new_id();
            items.push(PlaylistItem::from_song(&s, uid));
        }
        db.playlists.push(SavedPlaylist {
            id,
            title: title.into(),
            comment: comment.into(),
            start_minute: minute,
            items,
            ..Default::default()
        });
    };
    plist(&mut db, "MATINALE", "Réveil en musique", 6 * 60, 12, 1);
    plist(&mut db, "MIDI", "Les tubes du midi", 12 * 60, 10, 7);
    plist(&mut db, "AFTERWORK", "Retour du travail", 17 * 60, 14, 13);
    plist(&mut db, "NUIT", "Douceurs de nuit", 23 * 60, 12, 21);

    // événements précis
    let ev = |db: &mut Database, name: &str, time: u32, action: EventAction, timing: EventTiming| {
        let id = db.new_id();
        db.events.push(Event { id, name: name.into(), time, action, timing, ..Default::default() });
    };
    ev(&mut db, "Flash infos", 8 * 3600, EventAction::PlayFile("D:\\Infos\\flash.mp3".into()), EventTiming::Immediate);
    ev(&mut db, "Enregistrement émission", 19 * 3600, EventAction::StartRecorder(crate::model::RecRef::default()), EventTiming::Overlay);
    ev(&mut db, "Fin enregistrement", 20 * 3600, EventAction::StopRecorder(crate::model::RecRef::default()), EventTiming::Overlay);
    ev(&mut db, "Passage en automatique", 22 * 3600, EventAction::StartAutomation, EventTiming::First);

    // file d'attente initiale (chansons)
    for k in 0..14usize {
        let s = db.songs[(k * 7 + 2) % 90].clone();
        let uid = db.new_id();
        db.queue.push(PlaylistItem::from_song(&s, uid));
    }
    db
}
