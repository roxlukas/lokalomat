# ADR 0051: Same tools on the computer and the phone, MCP of the computer for the phone

- Status: accepted (owner, 2026-12-03)
- Date: 2026-12-03

## Context

ADR 0049/0050 gave the model on the phone three tools: `artifact_create`, `artifact_edit`
and `web_fetch`. The chat on the computer had none of them: only the MCP tools of Pro
(ADR 0012), whose client moved to the Pro repo with ADR 0035. Two more things were missing:

- the phone's chat with the computer (`/v1/chat/completions` of the gateway) had no tools;
- the model on the phone could not use the computer's MCP servers.

The owner wants the same tools in all three chats, with MCP of the computer as a Pro
feature, and the consent for an MCP tool with the policy "Ask" given on the phone.

## Decision

1. **Built-in tools on the computer** (`crates/engines/src/builtin.rs`):
   `artifact_create`, `artifact_edit` and `web_fetch`, with the same names, descriptions and
   rules as on the phone.
   - The chat's tool loop (`run_chat_inner`) offers them next to the `ToolHost` tools
     (Pro's MCP) and runs them itself. They never ask for consent and work in Free.
   - Only models that can call tools (`supports_tools`) get them; with a JSON schema none.
   - `ChatParams.builtin` says which ones: documents on by default, the web only while
     the globe button in the chat bar is on.
   - An artifact is stored with its answer: new column `messages.artifacts` (JSON, the
     snapshots `{id, version, title, type, content}`). Its marker `⟦artifact:N⟧` goes into
     the answer's text, as on the phone. The history for the model shows
     `[MD #1 v2: title]` instead.
   - The system prompt gets the text of one document for edits: the one the user opened
     last (`ChatParams.builtin.focus`), else the newest.
2. **`web_fetch` is shared** (`crates/web`, crate `lokalsi-web`, moved out of
   `phone-models`): http and https only, no local-network addresses, 2 MB, 25 s.
   - The computer turns the page into Markdown in Rust (`htmd`, main part chosen with
     `scraper`).
   - The phone keeps doing it in the page.
3. **UI**: the artifact chip and viewer move from `ui/src/mobile` to `ui/src/lib/artifacts`
   and serve both apps. On the computer, downloads use the save dialog and PDF uses the
   print dialog of the webview.
4. **Gateway tools pass through** (Free): `ChatRequest` gets the OpenAI `tools`, `Turn`
   gets `tool_calls` and the `tool` role. The answer streams `tool_calls` when the model
   wants a tool. The phone runs the loop itself, with its own `tools.ts`:
   - artifacts stay on the phone with the chat;
   - `web_fetch` runs on the phone;
   - MCP goes through the proxy.
   That keeps consent on the phone without a back channel from the computer.
5. **MCP proxy of the computer** (Pro, `GatewayExtension` in `api-gateway-pro`):
   - `GET /v1/tools` lists the MCP tools of the enabled servers: name `slug__tool`,
     description, parameters, `ask`, `remote` and the server's name. "Block" tools are
     left out.
   - `POST /v1/tools/call {name, arguments}` runs one and returns `{text, is_error}`.
   - The phone shows "Pozwól / Nie pozwalaj" before every tool with `ask`; "Always allow"
     is not offered on the phone (the policy stays the computer's).
   - With a free computer the routes are missing (404), and the phone offers no MCP tools.
6. **On the phone** the MCP tools of the computer join the local model's tools and the
   computer chat's tools while the phone is paired with a Pro computer and the plug button
   next to the globe is on (off by default: the descriptions take the small model's context). The tool-count
   limit and the context budget of ADR 0050 still apply: at most 8 MCP tools are offered
   to the model on the phone.

## Consequences

- Prompt injection from pages and MCP results reaches the model on every device; tools
  that change something keep asking (MCP "Ask"), built-ins only make documents and read
  public pages.
- `messages.artifacts` grows with every version, like the phone's chat list.
- Pro must implement `ToolHost` as before; the built-in tools do not go through it.
