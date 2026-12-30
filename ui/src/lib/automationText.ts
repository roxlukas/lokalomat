/** Names shown for nodes and sockets (ADR 0057). */
import { t } from './i18n/index.svelte';
import { ordered, type Graph, type GraphNode, type SocketSpec, type SocketType } from './automation';

export function kindName(kind: string): string {
  return t(`automations.kinds.${kind}`);
}

export function typeName(type: SocketType | null): string {
  return type ? t(`pipelines.ports.${type}`) : t('pipelines.ports.input');
}

/** The node's own label, or its kind with a number when the kind occurs more than once. */
export function nodeName(g: Graph, node: GraphNode): string {
  const label = node.label?.trim();
  if (label) return label;
  const same = ordered(g).filter((n) => n.kind === node.kind);
  const base = kindName(node.kind);
  return same.length > 1 ? `${base} ${same.findIndex((n) => n.id === node.id) + 1}` : base;
}

/** What an input socket is called in the list ("Tekst", "Zmienna {{topic}}", "Obraz"). */
export function socketName(node: GraphNode, socket: SocketSpec): string {
  if (node.kind === 'chat' && socket.name !== 'input' && socket.name !== 'image' && socket.type === 'text') {
    return t('automations.variable', { name: socket.name });
  }
  if (socket.type === 'number') return t(`automations.params.${socket.name}`);
  if (node.kind === 'join') return t('automations.joinPart', { n: socket.name.replace('text', '') });
  return typeName(socket.type);
}
