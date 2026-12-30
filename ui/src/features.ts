// Everything the app has: views, Workshop modes, Server tabs, start-up work
// (ADR 0075). Views and panels load when they open (dynamic imports).
import Hammer from '@lucide/svelte/icons/hammer';
import Boxes from '@lucide/svelte/icons/boxes';
import Cpu from '@lucide/svelte/icons/cpu';
import Server from '@lucide/svelte/icons/server';
import Settings from '@lucide/svelte/icons/settings';
import Search from '@lucide/svelte/icons/search';
import MessagesSquare from '@lucide/svelte/icons/messages-square';
import ChatCircle from 'phosphor-svelte/lib/ChatCircleIcon';
import Scales from 'phosphor-svelte/lib/ScalesIcon';
import LayoutGrid from '@lucide/svelte/icons/layout-grid';
import Plug from '@lucide/svelte/icons/plug';
import Workflow from '@lucide/svelte/icons/workflow';
import AudioLines from '@lucide/svelte/icons/audio-lines';
import PaintBrush from 'phosphor-svelte/lib/PaintBrushIcon';
import Microphone from 'phosphor-svelte/lib/MicrophoneIcon';
import SpeakerHigh from 'phosphor-svelte/lib/SpeakerHighIcon';
import MusicNotes from 'phosphor-svelte/lib/MusicNotesIcon';
import LibraryIcon from '@lucide/svelte/icons/library-big';
import Info from '@lucide/svelte/icons/info';
import { consent } from './lib/mcpConsent.svelte';
import {
  registerBlocker,
  registerInspectorSection,
  registerMock,
  registerSearchSource,
  registerServerTab,
  registerSlot,
  registerStartup,
  registerView,
  registerWorkshopMode,
} from './lib/registry';

// Browser preview (`npm run dev:ui`): stand-ins for the media, MCP, agent and automation commands.
registerMock(async (command, args) => (await import('./lib/mock.studio')).studioMockCall(command, args));

// The menu (ADR 0064): Search, Library, the Workshop's modes in place of the Workshop, then the rest.
registerView({ id: 'search', labelKey: 'nav.search', icon: Search, order: 5, load: () => import('./views/SearchView.svelte') });
registerView({ id: 'workshop', labelKey: 'nav.workshop', icon: Hammer, order: 25, load: () => import('./views/WorkshopView.svelte') });
registerView({ id: 'models', labelKey: 'nav.models', icon: Boxes, order: 50, load: () => import('./views/ModelsView.svelte') });
registerView({ id: 'engines', labelKey: 'nav.engines', icon: Cpu, order: 60, expert: true, load: () => import('./views/EnginesView.svelte') });
registerView({ id: 'server', labelKey: 'nav.server', icon: Server, order: 80, expert: true, load: () => import('./views/ServerView.svelte') });
registerView({ id: 'settings', labelKey: 'nav.settings', icon: Settings, order: 90, bottom: true, load: () => import('./views/SettingsView.svelte') });

// Chat and (Expert) decisions.
registerWorkshopMode({ id: 'chat', order: 10, icon: ChatCircle, example: true, load: () => import('./views/workshop/ChatPanel.svelte') });
registerWorkshopMode({ id: 'decision', order: 60, icon: Scales, expert: true, load: () => import('./views/workshop/DecisionPanel.svelte') });

// Inspector sections (ADR 0036): the chat model's parameters.
registerInspectorSection({ mode: 'chat', load: () => import('./views/workshop/ChatInspector.svelte') });

// The Search view looks in the chats: titles and messages (`list_sessions`).
registerSearchSource({
  id: 'chats',
  labelKey: 'search.chats',
  icon: MessagesSquare,
  order: 10,
  search: async (query) => (await import('./lib/search')).searchChats(query),
});

// The menu (ADR 0064): Search, Library, the Workshop's modes, Automations, Models…
// A grid, not a picture: the image mode has the picture-making icon (no mix-up).
registerView({ id: 'gallery', labelKey: 'nav.gallery', icon: LayoutGrid, order: 20, load: () => import('./views/GalleryView.svelte') });
// The Search view also looks in the Library.
registerSearchSource({
  id: 'library',
  labelKey: 'search.library',
  icon: LibraryIcon,
  order: 20,
  search: async (query) => (await import('./lib/library.svelte')).searchLibrary(query),
});
// The automation list sits in the sidebar, the editor gets the room (ADR 0062).
// Right after the Workshop's modes. The editor runs automations itself, so the
// Workshop's old automation mode is gone (ADR 0064).
registerView({
  id: 'pipelines',
  labelKey: 'nav.pipelines',
  icon: Workflow,
  order: 30,
  load: () => import('./views/PipelinesView.svelte'),
  rail: () => import('./lib/components/AutomationList.svelte'),
});
// The voice library is part of the voice mode: no menu entry, a button in the voice panel (ADR 0064).
registerView({
  id: 'voices',
  labelKey: 'nav.voices',
  icon: AudioLines,
  order: 40,
  hidden: true,
  menuMode: 'tts',
  load: () => import('./views/VoicesView.svelte'),
});
registerView({ id: 'tools', labelKey: 'nav.tools', icon: Plug, order: 70, load: () => import('./views/ToolsView.svelte') });

// "O nas": no menu entry, a button in Settings (ADR 0076).
registerView({ id: 'about', labelKey: 'nav.about', icon: Info, order: 95, hidden: true, load: () => import('./views/AboutView.svelte') });

registerServerTab({ id: 'agents', labelKey: 'server.tabs.agents', load: () => import('./lib/components/AgentsPanel.svelte') });
registerServerTab({ id: 'mcp', labelKey: 'server.tabs.mcp', load: () => import('./lib/components/McpPanel.svelte') });

registerSlot('overlay', () => import('./lib/components/McpConsentDialog.svelte'));
registerSlot('tool-call', () => import('./lib/components/ToolCallCard.svelte'));
registerBlocker(() => consent.current !== null);

registerStartup(async () => (await import('./lib/mcp.svelte')).initMcp());
registerStartup(async () => (await import('./lib/mcpConsent.svelte')).initConsent());

registerWorkshopMode({ id: 'image', order: 20, icon: PaintBrush, example: true, load: () => import('./views/workshop/ImagePanel.svelte') });
registerWorkshopMode({ id: 'stt', order: 30, icon: Microphone, example: true, load: () => import('./views/workshop/SttPanel.svelte') });
registerWorkshopMode({ id: 'tts', order: 40, icon: SpeakerHigh, example: true, load: () => import('./views/workshop/TtsPanel.svelte') });
registerWorkshopMode({ id: 'music', order: 50, icon: MusicNotes, example: true, load: () => import('./views/workshop/MusicPanel.svelte') });
registerSlot('chat-bar', () => import('./lib/components/ToolsChip.svelte'));

// Inspector sections of the media modes (ADR 0036); chat's comes with `./core`.
registerInspectorSection({ mode: 'image', load: () => import('./views/workshop/ImageInspector.svelte') });
registerInspectorSection({ mode: 'tts', load: () => import('./views/workshop/TtsInspector.svelte') });
registerInspectorSection({ mode: 'stt', load: () => import('./views/workshop/SttInspector.svelte') });
registerInspectorSection({ mode: 'music', load: () => import('./views/workshop/MusicInspector.svelte') });
