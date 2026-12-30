import { describe, expect, it } from 'vitest';
import {
  addNode,
  canConnect,
  connect,
  dropAfter,
  moveNodes,
  placeNode,
  feeds,
  inputSockets,
  layout,
  ordered,
  promptVariables,
  removeNode,
  results,
  setKind,
  sourceOptions,
  patchParams,
  validate,
  type Graph,
  type GraphNode,
  type NodeKind,
} from './automation';

function node(id: string, kind: NodeKind, params: GraphNode['params'] = {}, y = 0): GraphNode {
  return { id, kind, label: null, pos: { x: 0, y }, params };
}

function wire(from: string, out: string, to: string, input: string) {
  return { from: { node: from, socket: out }, to: { node: to, socket: input } };
}

/** in → c1 ⇒ (img, say, c2); topic → c2 (fan-in) */
function branching(): Graph {
  return {
    version: 1,
    nodes: [
      node('in', 'input_text'),
      node('topic', 'input_text', {}, 200),
      node('c1', 'chat', { prompt: 'Opisz scenę: {{input}}' }),
      node('img', 'image'),
      node('say', 'speak'),
      node('c2', 'chat', { prompt: '{{input}} w temacie {{topic}}' }),
    ],
    wires: [
      wire('in', 'text', 'c1', 'input'),
      wire('c1', 'text', 'img', 'prompt'),
      wire('c1', 'text', 'say', 'text'),
      wire('c1', 'text', 'c2', 'input'),
      wire('topic', 'text', 'c2', 'topic'),
    ],
  };
}

const codes = (g: Graph) => validate('x', g).map((i) => [i.node, i.wire, i.code]);

describe('automation graph (mirrors lokalsi_automations)', () => {
  it('converts only into text', () => {
    expect(feeds('subtitles', 'text')).toBe(true);
    expect(feeds('number', 'text')).toBe(true);
    expect(feeds('text', 'number')).toBe(false);
    expect(feeds('image', 'text')).toBe(false);
  });

  it('turns prompt variables and wired parameters into inputs', () => {
    expect(promptVariables('{{input}} w temacie {{topic}}, {{ bad }}, {{topic}}, {{a_1}}')).toEqual(['topic', 'a_1']);
    expect(inputSockets(node('c', 'chat', { prompt: '{{input}} – {{topic}}' })).map((s) => s.name)).toEqual(['input', 'topic', 'image']);
    const img = inputSockets(node('i', 'image', { wired: ['seed', 'nope'] }));
    expect(img.map((s) => [s.name, s.type])).toEqual([['prompt', 'text'], ['seed', 'number']]);
  });

  it('accepts a branching graph and orders it', () => {
    const g = branching();
    expect(codes(g)).toEqual([]);
    const ids = ordered(g).map((n) => n.id);
    expect(ids.indexOf('in')).toBeLessThan(ids.indexOf('c1'));
    expect(ids.indexOf('c1')).toBeLessThan(ids.indexOf('c2'));
    expect(ids.indexOf('topic')).toBeLessThan(ids.indexOf('c2'));
    expect(results(g).map((n) => n.id)).toEqual(['img', 'say', 'c2']);
  });

  it('reports loops, wire and node problems', () => {
    const g = branching();
    g.wires.push(wire('c2', 'text', 'c1', 'image'));
    g.wires.push(wire('in', 'text', 'c1', 'input'));
    g.wires.push(wire('in', 'nope', 'say', 'text'));
    const c = codes(g);
    expect(c).toContainEqual([null, 5, 'type_mismatch']);
    expect(c).toContainEqual(['c1', null, 'cycle']);
    expect(c).toContainEqual(['c2', null, 'cycle']);
    expect(c).not.toContainEqual(['img', null, 'cycle']);
    expect(c).toContainEqual([null, 6, 'input_taken']);
    expect(c).toContainEqual([null, 7, 'unknown_socket']);

    const h = branching();
    h.wires = h.wires.filter((w) => w.to.socket !== 'topic');
    h.nodes.push(node('d', 'decide', { question: null }));
    h.nodes[4]!.params.after = ['img'];
    const d = codes(h);
    expect(d).toContainEqual(['c2', null, 'missing_input']);
    expect(d).toContainEqual(['topic', null, 'unused_input']);
    expect(d).toContainEqual(['d', null, 'no_question']);
    expect(d).toContainEqual(['say', null, 'bad_after']);
    expect(validate(' ', { version: 1, nodes: [], wires: [] }).map((i) => i.code)).toEqual(['no_name', 'no_nodes']);
  });

  it('offers only sources that fit and make no loop', () => {
    const g = branching();
    const c1 = g.nodes.find((n) => n.id === 'c1')!;
    const ids = sourceOptions(g, c1, inputSockets(c1)[0]!).map((n) => n.id);
    // c2 and say/img hang below c1; images and audio do not feed text
    expect(ids).toEqual(['in', 'topic']);
  });

  it('adds, wires, retypes and removes nodes', () => {
    let g: Graph = { version: 1, nodes: [], wires: [] };
    // a first chat step gets a new text input
    let r = addNode(g, 'chat');
    g = r.graph;
    expect(g.nodes.map((n) => n.kind)).toEqual(['chat', 'input_text']);
    expect(codes(g)).toEqual([]);
    // speak reads the chat
    r = addNode(g, 'speak');
    g = r.graph;
    expect(g.wires.at(-1)).toEqual(wire('n1', 'text', r.id, 'text'));
    // transcribe reads the speech
    r = addNode(g, 'transcribe');
    expect(r.graph.wires.at(-1)).toEqual(wire('n2', 'audio', r.id, 'audio'));
    // on an empty graph it gets a new audio input
    expect(addNode({ version: 1, nodes: [], wires: [] }, 'transcribe').graph.nodes.at(-1)!.kind).toBe('input_audio');
    // the speak node becomes an image node: its input socket is renamed, so the wire goes
    g = setKind(g, 'n2', 'image');
    expect(g.wires.some((w) => w.to.node === 'n2')).toBe(false);
    g = connect(g, 'n1', 'n2', 'prompt');
    expect(codes(g)).toEqual([]);
    // a new variable in the prompt needs a wire; removing it drops the wire
    g = patchParams(g, 'n1', { prompt: '{{input}} {{style}}' });
    expect(codes(g)).toContainEqual(['n1', null, 'missing_input']);
    g = connect(g, 'in1', 'n1', 'style');
    g = patchParams(g, 'n1', { prompt: '{{input}}' });
    expect(g.wires.some((w) => w.to.socket === 'style')).toBe(false);
    g = removeNode(g, 'n1');
    expect(g.wires.some((w) => w.from.node === 'n1' || w.to.node === 'n1')).toBe(false);
  });

  it('lays nodes out in columns by depth', () => {
    const g = layout(branching());
    const pos = (id: string) => g.nodes.find((n) => n.id === id)!.pos;
    expect(pos('in').x).toBe(0);
    expect(pos('c1').x).toBe(300);
    expect(pos('c2').x).toBe(600);
    expect(pos('img').x).toBe(600);
    expect(pos('img').y).not.toBe(pos('c2').y);
  });
});

describe('join texts node', () => {
  it('needs two texts and takes up to four', () => {
    const j = node('j', 'join');
    expect(inputSockets(j).map((s) => [s.name, s.required])).toEqual([
      ['text1', true],
      ['text2', true],
      ['text3', false],
      ['text4', false],
    ]);
    const g: Graph = {
      version: 1,
      nodes: [node('a', 'input_text'), node('n', 'input_number'), j],
      wires: [wire('a', 'text', 'j', 'text1'), wire('n', 'number', 'j', 'text2')],
    };
    expect(codes(g)).toEqual([]);
  });
});

describe('canvas helpers', () => {
  it('places, moves and checks wires', () => {
    let g = branching();
    const r = placeNode(g, 'image', { x: 1000.4, y: 20.6 });
    g = r.graph;
    expect(g.nodes.at(-1)).toMatchObject({ id: 'n1', kind: 'image', pos: { x: 1000, y: 21 } });
    // a spot taken by a node moves down until it is free
    expect(placeNode(g, 'chat', { x: 1010, y: 21 }).graph.nodes.at(-1)!.pos).toEqual({ x: 1010, y: 181 });
    expect(placeNode(g, 'input_audio', { x: 0, y: 0 }).id).toBe('in1');
    g = moveNodes(g, [{ id: 'c1', pos: { x: 5.2, y: 7.7 } }]);
    expect(g.nodes.find((n) => n.id === 'c1')!.pos).toEqual({ x: 5, y: 8 });
    // a chat output fits an image prompt; audio does not; a loop is refused
    expect(canConnect(g, 'c1', 'n1', 'prompt')).toBe(true);
    expect(canConnect(g, 'say', 'n1', 'prompt')).toBe(false);
    expect(canConnect(g, 'c2', 'c1', 'input')).toBe(false);
    expect(canConnect(g, 'c1', 'c1', 'input')).toBe(false);
    expect(canConnect(g, 'c1', 'n1', 'nope')).toBe(false);
  });

  it('drops a gate link', () => {
    const g: Graph = {
      version: 1,
      nodes: [node('in', 'input_text'), node('d', 'decide'), node('c', 'chat', { prompt: '{{input}}', after: ['d'] })],
      wires: [wire('in', 'text', 'd', 'text'), wire('in', 'text', 'c', 'input')],
    };
    expect(dropAfter(g, 'c', 'd').nodes[2]!.params.after).toEqual([]);
  });
});
