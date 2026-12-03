# ADR 0050: Tool loop on the phone: artifact_edit and web_fetch

- Status: accepted (owner, 2026-12-03)
- Date: 2026-12-03

## Context

ADR 0049 gave the model on the phone one tool, `artifact_create`, run inside the Kotlin
plugin. The owner's plan for minimal agents on the phone:

- **artifact_edit**: change a document already made;
- **web_fetch**: read a web page. It is off until the user turns it on with a globe button
  just left of the stats button. Paid search is out, because the app is free;
- **MCP later**: remote servers on the phone, and the computer's servers through the
  desktop app acting as an MCP proxy.

Those tools need the page's state (the chat's documents), the network, and later the
user's yes before a call. Kotlin cannot reach any of them.

## Decision

1. **The page defines and runs the tools.**
   - `generate` gets `tools`: each tool's JSON description (name, description, parameters).
   - The plugin wraps each in a `PageTool` (`OpenApiTool`). LiteRT-LM keeps calling
     tools itself (`automaticToolCalling`).
   - `PageTool.execute` blocks on `ToolBridge`, which sends
     `{"toolCall": {id, name, arguments}}` on the answer's channel and waits up to 90 s.
   - The page runs the tool (`tools.ts`) and answers with the new plugin command
     `tool_result(id, result)`.
   - Stopping the answer releases every waiting call, so `cancelProcess` is not held up.
   - The log has only the tool's name. Arguments and results never reach it.
   - We keep the runtime's own tool-call handling instead of rebuilding the turn format
     ourselves. The page still decides everything, which is where a "Pozwól" step for MCP
     tools will go.
   - `ArtifactTool.kt` is gone; `artifact_create` now runs in the page as well.
2. **Versions of documents.**
   - Each snapshot an answer keeps has an `id` (the document's number in the chat) and a
     `version`. The model sees them as `[MD #1 v2: title]`.
   - `artifact_create` with the title and type of an existing document makes a new
     version of it.
   - The chip shows "wersja 2". The viewer steps through the versions with arrows: old
     versions stay, so an edit can be undone by looking back.
   - Chats from before this change number their documents in order, version 1.
3. **`artifact_edit(id, old_text, new_text)`**:
   - It replaces one piece of text. An exact match comes first. If there is none, runs
     of white space match any white space, because small models drop spaces and line
     breaks.
   - Zero or several matches return an `error` with a hint, and the model can try again.
   - To edit, the model must see the text. The system instruction gets the text of
     **one** document, cut at 12 000 characters: the one the user opened last in this
     chat, else the newest. Not all of them, to spare the small context.
4. **`web_fetch(url)`**:
   - The Rust command `web_fetch` (`crates/phone-models/src/web.rs`) reads one page:
     - http and https only;
     - no localhost, private, link-local, carrier-NAT or other non-public addresses, as an
       IP, after DNS (a resolver that drops them) and on every redirect;
     - at most 2 MB and 25 s;
     - text types only.
     A model reading a hostile page must not reach the router or the computer.
   - The page keeps the main part (`main`, `role="main"` or a single `article`; a page
     of article cards stays whole), drops menus, footers, forms and
     pictures, makes links absolute and converts the HTML to Markdown with the
     converter from ADR 0049.
   - The model gets about a quarter of its context window, at most 8 000 characters
     (3 686 for LiteRT-LM's own 4096 tokens on Auto). With all 8 000 characters a page
     and the document made from it did not fit in 4096 tokens: the tool call was cut and
     the runtime gave its raw text (`<|tool_call>…`). The page never shows such text;
     the chat says the answer did not fit instead.
   - The globe button turns the tool on (`aria-pressed`, remembered on the phone). It is
     off by default, because questions then leave the phone.
5. **Lenient arguments.** Gemma 4 E2B writes the type in many ways ("markdown", and
   on the phone also values that are neither). On 2026-12-03 an error for an unknown
   type made it give up after two tries. So `type` is never an error: "htm…" means HTML,
   "md" or "markdown" means Markdown, anything else is decided by the content (a page
   starts with a tag).
6. With a JSON schema the model still gets no tools. The Inspector's "Dokumenty" switch
   now covers `artifact_create` and `artifact_edit`.

## Consequences

- Prompt injection: page text is untrusted and goes to the model.
  - Today the tools can only make or change documents in the chat and read other public
    pages. A hostile page could still make the model call `web_fetch` with chat text in
    the address.
  - That is why the globe is off by default. Tools with side effects (MCP) will need the
    user's yes per call.
- Every version of a document is a full copy in the chat list (localStorage). Long
  documents edited many times use storage quickly; a limit can come later.
- Next steps: MCP on the phone (remote servers, then the desktop as MCP proxy) on top of
  the same bridge, with a "Pozwól" step for tools that change something.
