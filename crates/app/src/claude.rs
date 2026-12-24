// Claude's own character, with a winter hat. He belongs to Anthropic; see
// docs/third-party.md. Building without the feature "claude-character" shows
// Deskside's own instead.
const KIND: Kind = Kind {
    rows: &[(2.0, 8.0); 6],
    tall: 6.0,
    shaded: false,
    eyes: [(3.0, 1.0), (8.0, 1.0)],
    eye_tall: 1.0,
    arms: 2.0,
    reach: 2.0,
    legs: [2.0, 4.0, 7.0, 9.0],
    hat: &[
        ".....bbb..........",
        "....bBbBb.........",
        "....bbBbb.........",
        ".....bbbbbbb......",
        "...bbBbBBbBBbb....",
        "..bbBBbBBbBBbBb...",
        "..bBBbBBbBBbBBbb..",
        ".bBbBBbBBbBBbBBbb.",
        ".bbbbbbbbbbbbbbbb.",
        ".BbBBbBBbBBbBBbBb.",
    ],
    hat_at: (1.5, -4.5),
};

