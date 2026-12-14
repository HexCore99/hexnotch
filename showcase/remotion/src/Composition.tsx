import {
  AbsoluteFill,
  Composition,
  Easing,
  interpolate,
  OffthreadVideo,
  Sequence,
  staticFile,
  useCurrentFrame,
  useVideoConfig,
} from "remotion";

const shots = [
  ["opening", "WiNotch", "Hover to open your workspace.", 0.32],
  ["search", "Find the brief.", "Search apps, files and folders.", 0.5],
  [
    "clipboard-search",
    "Pick up your notes.",
    "Search your clipboard history.",
    0.5,
  ],
  ["done", "Check it off.", "Keep tasks on your calendar.", 0.12],
  ["focus", "Make time for focus.", "Start a 25-minute session.", 0.4],
  ["daily-usage", "See where time went.", "Compare app usage by day.", 0.5],
  ["idle", "Keep it minimal.", "Let the clock shrink when idle.", 4.5],
] as const;
const ease = {
  extrapolateLeft: "clamp",
  extrapolateRight: "clamp",
  easing: Easing.bezier(0.22, 0.7, 0.26, 1),
} as const;
const Title: React.FC<{ heading: string; line: string; end?: boolean }> = ({
  heading,
  line,
  end,
}) => {
  const t = useCurrentFrame() / useVideoConfig().fps;
  const a = interpolate(t, [0.06, 0.65], [0, 1], ease);
  const b = interpolate(t, [0.26, 0.88], [0, 1], ease);
  return (
    <div
      style={{
        position: "absolute",
        width: "100%",
        top: end ? 394 : 732,
        textAlign: "center",
        opacity: end ? 1 : interpolate(t, [4.45, 4.98], [1, 0], ease),
      }}
    >
      <div
        style={{
          fontSize: end ? 146 : 86,
          fontWeight: 600,
          letterSpacing: end ? -7 : -3.6,
          lineHeight: 1.2,
          opacity: a,
          transform: `translateY(${(1 - a) * 20}px)`,
        }}
      >
        {heading}
      </div>
      <div
        style={{
          fontSize: 40,
          fontWeight: 400,
          letterSpacing: -0.8,
          marginTop: 15,
          color: "#485263",
          opacity: b,
          transform: `translateY(${(1 - b) * 12}px)`,
        }}
      >
        {line}
      </div>
    </div>
  );
};
const Shot: React.FC<{ shot: (typeof shots)[number] }> = ({
  shot: [id, heading, line, trim],
}) => {
  const { fps } = useVideoConfig();
  const t = useCurrentFrame() / fps;
  const zoom = interpolate(t, [0, 5], [1, 1.027], ease);
  return (
    <AbsoluteFill>
      <OffthreadVideo
        muted
        src={staticFile(id + ".mp4")}
        trimBefore={Math.round(trim * fps)}
        style={{
          position: "absolute",
          width: 1800,
          left: 60,
          top: 0,
          transformOrigin: "top center",
          transform: `scale(${zoom})`,
          maskImage:
            "linear-gradient(black 69%,transparent 76%),linear-gradient(to right,transparent,black 6%,black 94%,transparent)",
          maskComposite: "intersect",
        }}
      />
      <Title heading={heading} line={line} />
    </AbsoluteFill>
  );
};
const Intro = () => {
  const { fps } = useVideoConfig();
  return (
    <AbsoluteFill
      style={{
        backgroundColor: "#e8edf2",
        fontFamily: "Segoe UI, Arial, sans-serif",
        color: "#111823",
      }}
    >
      {shots.map((shot, i) => (
        <Sequence
          key={shot[0]}
          name={shot[0]}
          from={i * 5 * fps}
          durationInFrames={5 * fps}
        >
          <Shot shot={shot} />
        </Sequence>
      ))}
      <Sequence from={35 * fps} name="Signature">
        <Title end heading="WiNotch" line="A desktop notch for Windows 11." />
      </Sequence>
    </AbsoluteFill>
  );
};
export const MyComposition = () => (
  <Composition
    id="WiNotch"
    component={Intro}
    durationInFrames={38 * 60}
    fps={60}
    width={1920}
    height={1080}
  />
);

