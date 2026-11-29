import { cloud, diagram, legend, mindmap, renderInBrowser, svgMeasurer } from 'svg-diagram/browser';

const TONES = ['plain', 'accent', 'new', 'changed', 'removed', 'muted', 'danger', 'solid', 'solid-danger'] as const;
const TAG_TONES = ['accent', 'muted', 'danger'] as const;
const LINES = ['solid', 'dashed', 'dotted'] as const;
type Tone = (typeof TONES)[number];
type TagTone = (typeof TAG_TONES)[number];
type Line = (typeof LINES)[number];
type Tag = { text: string; tone?: TagTone };
type Branch = {
  label: string;
  sub?: string;
  tone?: Tone;
  edge?: { tone?: TagTone; line?: Line };
  tags?: Tag[];
  children?: Branch[];
};
// The legend is fixed text: it never comes from the request.
const LEGEND = [
  { label: '賛成の理由（青の実線）', line: 'solid', arrow: 'none' },
  { label: '反対の理由（赤の破線）', line: 'dashed', arrow: 'none' },
  { label: '決定（濃い青）', tone: 'solid' },
  { label: '宿題（薄い青）', tone: 'accent' },
  { label: '未回答の問い（赤）', tone: 'danger' },
  { label: '要確認（薄い箱。確信度が低い）', tone: 'muted' },
] as const;
const ARROWS = ['ab', 'ac', 'bd', 'cd', 'dd'] as const;
type Arrow = (typeof ARROWS)[number];
type CloudAssumption = { on: Arrow; text: string; injection?: string };
type CloudInput = { a: string; b: string; c: string; d: string; d2: string; assumptions?: CloudAssumption[] };
// The contract is version 2 only: a version 1 request is rejected.
type Request = { version: 2; kind: 'map'; root: Branch } | { version: 2; kind: 'cloud'; cloud: CloudInput };
// svg-diagram's cloud() takes at most 120 UTF-16 units per box and 12 assumptions.
const CLOUD_UNITS = 120;
const CLOUD_ASSUMPTIONS = 12;
// svg-diagram's cloud has boxes of at most (width - 220) / 3 px and does not break
// a long unbroken run (a URL, an identifier), so such a run overlaps its neighbour
// and the render fails. A failed render is tried again on a wider figure; the first
// width that renders is used (PR #45 review m1).
const CLOUD_WIDTHS = [940, 1400, 2000, 3000] as const;

const oneOf = <T extends string>(list: readonly T[], value: unknown): value is T =>
  typeof value === 'string' && (list as readonly string[]).includes(value);

// The input is data from the app; only the library's own names pass. A tag is
// at most 8 code points and non-empty, a branch has at most 3 tags, and the
// root has no edge (svg-diagram rejects it).
function sanitize(branch: Branch, isRoot = true): Branch {
  const { label, sub, tone, edge, tags, children } = branch;
  const cleanTags = (Array.isArray(tags) ? tags : [])
    .filter((tag) => typeof tag?.text === 'string' && tag.text.length > 0 && [...tag.text].length <= 8)
    .slice(0, 3)
    .map((tag) => ({ text: tag.text, ...(oneOf(TAG_TONES, tag.tone) ? { tone: tag.tone } : {}) }));
  const cleanEdge = !isRoot && edge && typeof edge === 'object'
    ? {
        ...(oneOf(TAG_TONES, edge.tone) ? { tone: edge.tone } : {}),
        ...(oneOf(LINES, edge.line) ? { line: edge.line } : {}),
      }
    : undefined;
  return {
    label,
    ...(sub === undefined ? {} : { sub }),
    ...(oneOf(TONES, tone) ? { tone } : {}),
    ...(cleanEdge && Object.keys(cleanEdge).length ? { edge: cleanEdge } : {}),
    ...(cleanTags.length ? { tags: cleanTags } : {}),
    ...(children?.length ? { children: children.map((child) => sanitize(child, false)) } : {}),
  };
}

function depth(branch: Branch): number {
  return 1 + Math.max(0, ...(branch.children ?? []).map(depth));
}

let active = false;

const validText = (value: unknown): value is string =>
  typeof value === 'string' && value.length > 0 && value.length <= CLOUD_UNITS;

// Returns the cleaned input, or null when anything is outside the contract.
function sanitizeCloud(input: CloudInput): CloudInput | null {
  if (!input || typeof input !== 'object') return null;
  const { a, b, c, d, d2, assumptions } = input;
  if (![a, b, c, d, d2].every(validText)) return null;
  const list = Array.isArray(assumptions) ? assumptions : [];
  if (list.length > CLOUD_ASSUMPTIONS) return null;
  const clean: CloudAssumption[] = [];
  for (const item of list) {
    if (!item || !oneOf(ARROWS, item.on) || !validText(item.text)) return null;
    if (item.injection !== undefined && !validText(item.injection)) return null;
    clean.push({
      on: item.on,
      text: item.text,
      ...(item.injection === undefined ? {} : { injection: item.injection }),
    });
  }
  return { a, b, c, d, d2, ...(clean.length ? { assumptions: clean } : {}) };
}

async function render(request: Request) {
  if (request?.version !== 2) return { error: 'invalid_input' };
  if (request.kind !== 'map' && request.kind !== 'cloud') return { error: 'invalid_input' };
  // A map needs a `root` object (PR #45 review n2).
  if (request.kind === 'map' && (!request.root || typeof request.root !== 'object')) return { error: 'invalid_input' };
  const cleanCloud = request.kind === 'cloud' ? sanitizeCloud(request.cloud) : null;
  if (request.kind === 'cloud' && !cleanCloud) return { error: 'invalid_input' };
  if (active) return { error: 'busy' };
  active = true;
  try {
    await document.fonts.ready;
    const measure = svgMeasurer();
    try {
      const build = (width: number) => {
        if (cleanCloud) {
          const { a, b, c, d, d2, assumptions } = cleanCloud;
          return diagram({ title: '対立解消図', appearance: 'light', theme: 'blue', wrap: 'bunsetsu-soft', width, maxWidth: width })
            .add(cloud({ a, b, c, d, d2 }, { maxNodeW: Math.floor((width - 220) / 3), ...(assumptions ? { assumptions } : {}) }));
        }
        // A right-facing mindmap needs room for each column. The app scrolls the
        // resulting image at its native scale, so the default 940px is a floor.
        const root = (request as { root: Branch }).root;
        const mapWidth = Math.max(940, 40 + depth(root) * 370);
        return diagram({ title: '議論マップ', appearance: 'light', theme: 'blue', wrap: 'bunsetsu-soft', width: mapWidth, maxWidth: mapWidth })
          .add(mindmap(sanitize(root), { layout: 'right', maxNodeW: 320 }))
          .add(legend([...LEGEND]));
      };
      let result = await renderInBrowser(build(CLOUD_WIDTHS[0]), { measure });
      if (cleanCloud) {
        for (const width of CLOUD_WIDTHS.slice(1)) {
          if (result.xml.length || result.verdict.ok) break;
          result = await renderInBrowser(build(width), { measure });
        }
      }
      if (result.xml.length) return { error: 'invalid_svg' };
      if (!result.verdict.ok) return { error: 'render_failed' };
      if (new TextEncoder().encode(result.svg).length > 1024 * 1024) {
        return { error: 'limit_exceeded' };
      }
      return { svg: result.svg, width: Math.ceil(result.width), warning: result.verdict.warnings.length > 0 };
    } finally {
      measure.dispose();
    }
  } catch {
    return { error: 'render_failed' };
  } finally {
    active = false;
  }
}

if (!globalThis.__meetingramDiagram) {
  Object.defineProperty(globalThis, '__meetingramDiagram', { value: render });
}
