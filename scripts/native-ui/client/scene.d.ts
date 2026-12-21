/** Browser scene fields consumed from the local presentation package. */
interface SceneNode {
  kind: string;
  text: string;
  style: string;
  key: string;
  value: number;
  size: number;
  action: string;
  children: SceneNode[];
}
interface ScenePass {
  vertex: string;
  fragment: string;
  blend: string;
  primitive: "screen" | "edge" | "point" | "label";
  width: number;
  extent: number[];
  smallExtent: number[];
  offset?: number[];
  smallOffset?: number[];
  font: string;
  smallFont: string;
  color: string;
  highlight: string;
  shadow: string;
  blur: number;
  secondary: string;
  smallSecondary: string;
  muted: string;
  line: number;
  smallLine: number;
  lines: number;
  smallLines: number;
}
interface SceneData {
  css: string;
  digest: string;
  directory: [number, string][];
  files: Record<string, string>;
  design: {
    passes: ScenePass[];
    embeddedInsets: number[];
    layout: {
      motion: number[];
      byOrder: boolean;
      zoom: number[];
      compactAt: number;
      mobileInsets: number[];
      insets: number[];
      mobile: number[][];
      points: number[][];
      edges: number[][];
      smallHit: number[];
      hit: number[];
    };
  };
}
interface ScenePoint {
  node: SceneNode;
  hit: HTMLButtonElement;
  tex: WebGLTexture;
  sig?: string;
  pass?: ScenePass;
  since: number;
  x: number;
  y: number;
  active: number;
}
interface SceneSurface {
  host: HTMLElement;
  pause: boolean;
  update(nodes: SceneNode[]): void;
  tool(key: string): void;
  dispose(): void;
}
declare function fail(problem: unknown): void;
declare const DATA: SceneData;
declare const Surface: new (
  host: HTMLElement,
  asset: SceneData,
  activate: (node: SceneNode) => void,
) => SceneSurface;
