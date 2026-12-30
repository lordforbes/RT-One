'use strict';
// RT One's server answers in French, whatever language its window uses. Its replies are put into English here.

const ENGLISH = [
  [/verrouillée|\(« Bloc »\)/, 'The queue is locked, so nothing was changed.'],
  [/n'est plus dans la file/, 'That item is no longer in the queue.'],
  [/publicités bloquée/, "RT One's settings don't allow commercials to be removed."],
  [/n'est plus à l'antenne|Trop tard pour changer/, 'Too late: that item is no longer on air.'],
  [/^Remplacé par : (.*)/, 'Replaced with $1'],
  [/Aucune autre chanson/, 'No other song fits.'],
  [/^Permission refusée : (.*)/, "Your account isn't allowed to do that. Permissions are set in RT One, under Remote control."],
  [/Nom d'utilisateur, mot de passe ou jeton refusé|Accès refusé|Session impossible/, 'The name or password was not accepted.'],
  [/Trop de mots de passe refusés/, 'Too many wrong passwords. Wait a minute, then try again.'],
  [/n'accepte que les liaisons chiffrées/, 'RT One only accepts encrypted connections: the address must start with https://'],
  [/modifiée dans RT One entre-temps/, 'This playlist was changed in RT One in the meantime.'],
  [/est (déjà )?(ouverte|réservée|en cours de modification)|[Dd]éjà ouverte/, 'Somebody else has this open.'],
  [/[Pp]laylist(?: « (.*) »)? introuvable|Playlist introuvable|playlist n'existe plus/, 'That playlist is no longer in RT One.'],
  [/Modèle introuvable/, 'That template is no longer in RT One.'],
  [/[Cc]hanson introuvable|chansons? n(?:e sont|'est) plus dans la base/, 'That song is no longer in the library.'],
  [/Jingle introuvable/, 'That jingle is no longer in RT One.'],
  [/action n'existe plus/, 'That action set is no longer in RT One.'],
  [/Son inconnu de RT One/, "RT One doesn't know that sound."],
  [/pas connu de RT One/, "RT One only plays files it has received or already has in its library."],
  [/introuvable sur le PC|[Ff]ichier.*introuvable|introuvable/, "The audio file is missing on the RT One server. The built-in demo songs have none: upload your own on the Songs screen."],
  [/Format non accepté/, 'RT One accepts WAV, MP3, FLAC, OGG, M4A and AAC files.'],
  [/audio illisible/, "RT One can't read that audio file."],
  [/Chanson non ajoutée/, 'The song was not added.'],
  [/interprète et le titre doivent être remplis/, 'Fill in both the artist and the title.'],
  [/RT One est occupé/, 'RT One is busy. Try again in a moment.'],
  [/recherche CueRT est déjà en cours/, 'RT One is already looking up cue points. Wait until it has finished.'],
  [/Message vide/, 'The message is empty.'],
  [/^(.*) est déjà en direct/, '$1 already has control.'],
  [/déjà en direct|prise d'antenne/, 'Somebody else already has control.'],
  [/Fonction inconnue/, "This version of RT One doesn't know that command."],
  [/Aucun jour à venir/, 'No coming day matches those dates and days.'],
  [/^(Demande|Fiche|Modification|Numéro)(?: | in)?.*invalide/, 'RT One did not accept that change.'],
  [/Publicité désactivée/, 'Commercials are off'],
  [/Aucun signal|aucun son n'arrive/i, 'No sound is reaching the encoders'],
];
const LABELS_EN = {
  Récurrent: 'Recurrent', Nouveauté: 'New', Découverte: 'Discovery', Variété: 'French pop', Alternatif: 'Alternative', Ballade: 'Ballad', Français: 'French', Anglais: 'English', Espagnol: 'Spanish', Italien: 'Italian',
  Allemand: 'German', Portugais: 'Portuguese', Japonais: 'Japanese', Néerlandais: 'Dutch', Arabe: 'Arabic', Créole: 'Creole', Autre: 'Other', Autres: 'Other', Électro: 'Electro', Classique: 'Classical', 'Années 80': '80s', 'Années 90': '90s', 'Musique du monde': 'World', Métal: 'Metal', Latino: 'Latin', Instrumentale: 'Instrumental',
};
/** The names RT One starts with for categories, styles and languages. Your own are shown as they are. */
const named = (name) => LABELS_EN[name] || name;

const FRENCH = /(?<![\p{L}])(le|la|les|une|des|du|est|pas|dans|pour|avec|cette|ce|votre|aucune?|impossible|sur|sont|été)(?![\p{L}])/giu;
/** For RT One's own replies only: a title typed by somebody may well be in French. */
function english(msg) {
  const said = String(msg ?? '');
  for (const [re, en] of ENGLISH) {
    const m = said.match(re);
    if (m) return en.replace(/\$1/g, m[1] || '');
  }
  return (said.match(FRENCH) || []).length >= 2 ? `RT One refused that. Its own message, in French: ${said}` : said;
}
