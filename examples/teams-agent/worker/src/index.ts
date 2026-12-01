// Sends a Pattie voice agent into a Microsoft Teams meeting, one container per meeting.
//
//   POST   /meetings              {"url": "<Teams link>", "name"?: "..."}  -> {"id": "..."}
//   GET    /meetings/:id          the agent's state and Device stats
//   GET    /meetings/:id/screenshot
//   DELETE /meetings/:id          the agent hangs up and the container stops
//
// Every request needs `Authorization: Bearer <JOIN_TOKEN>`: without it, anyone who found
// this Worker could send an agent into any meeting.

import { DurableObject } from "cloudflare:workers";

interface Env {
	MEETING_AGENT: DurableObjectNamespace<MeetingAgent>;
	// A realtime ElevenLabs Agent if ELEVENLABS_AGENT_ID is set (plus ELEVENLABS_API_KEY
	// for a private agent); otherwise the pipeline, through the Gateway or OpenAI.
	ELEVENLABS_AGENT_ID?: string;
	ELEVENLABS_API_KEY?: string;
	// The agent's output format if it isn't pcm_16000, such as pcm_24000.
	ELEVENLABS_OUTPUT_FORMAT?: string;
	AI_GATEWAY_API_KEY?: string;
	OPENAI_API_KEY?: string;
	JOIN_TOKEN: string;
}

const PORT = 8080;
// The container stays up this long after the Durable Object goes quiet. A meeting runs
// with no requests coming in, so this is the cap on a meeting, not an idle timer. The
// agent exits by itself when the meeting ends, which is what normally stops it.
const MAX_MEETING_MS = 2 * 60 * 60 * 1000;
const TEAMS_HOSTS = ["teams.microsoft.com", "teams.live.com", "teams.cloud.microsoft"];

export default {
	async fetch(request: Request, env: Env): Promise<Response> {
		if (!authorized(request, env)) return json({ error: "unauthorized" }, 401);

		const url = new URL(request.url);
		const parts = url.pathname.split("/").filter(Boolean);
		if (parts[0] !== "meetings") return json({ error: "not found" }, 404);

		if (parts.length === 1 && request.method === "POST") {
			const body = (await request.json().catch(() => null)) as { url?: string; name?: string } | null;
			if (!body?.url || !isTeamsLink(body.url)) {
				return json({ error: "url must be an https Microsoft Teams meeting link" }, 400);
			}
			const id = crypto.randomUUID();
			try {
				await env.MEETING_AGENT.getByName(id).join(body.url, body.name);
			} catch (error) {
				// join() has already stopped the container, so nothing is left running.
				return json({ error: `the agent didn't start: ${String(error)}` }, 502);
			}
			return json({ id }, 201);
		}

		const id = parts[1];
		if (!id) return json({ error: "not found" }, 404);
		const agent = env.MEETING_AGENT.getByName(id);
		if (parts.length === 2 && request.method === "GET") return agent.forward("GET", "/status");
		if (parts[2] === "screenshot" && request.method === "GET") return agent.forward("GET", "/screenshot");
		if (parts.length === 2 && request.method === "DELETE") return agent.leave();
		return json({ error: "not found" }, 404);
	},
} satisfies ExportedHandler<Env>;

export class MeetingAgent extends DurableObject<Env> {
	private monitoring: Promise<void> | undefined;

	constructor(ctx: DurableObjectState, env: Env) {
		super(ctx, env);
		const container = ctx.container;
		if (container?.running) {
			void ctx.blockConcurrencyWhile(() => container.setInactivityTimeout(MAX_MEETING_MS));
			this.observeExit();
		}
	}

	async join(teamsUrl: string, name?: string): Promise<void> {
		const container = this.ctx.container!;
		if (container.running) return;
		container.start({
			image: container.images.base,
			// One Chromium rendering one call wants 1-2 cores and a few GiB.
			instance: { vcpu: 2, memoryMib: 6144, diskMb: 12000 },
			// WebRTC media goes straight out, not through an HTTP intercept.
			enableInternet: true,
			env: {
				TEAMS_URL: teamsUrl,
				...modelKey(this.env),
				...(name ? { BOT_NAME: name } : {}),
			},
		});
		this.observeExit();
		try {
			await container.setInactivityTimeout(MAX_MEETING_MS);
			await this.waitForHealth();
		} catch (error) {
			// The caller gets no id for a failed join, so it couldn't DELETE this
			// container later. Stop it here, or it would run until MAX_MEETING_MS.
			await container.destroy(error).catch(() => {});
			throw error;
		}
	}

	async forward(method: string, path: string): Promise<Response> {
		const container = this.ctx.container!;
		if (!container.running) return json({ state: "stopped" });
		return container.getTcpPort(PORT).fetch(`http://container${path}`, { method });
	}

	async leave(): Promise<Response> {
		const container = this.ctx.container!;
		if (!container.running) return json({ state: "stopped" });
		const response = await this.forward("POST", "/leave").catch(() => null);
		// The agent exits once it has hung up; SIGTERM is the backstop.
		this.ctx.waitUntil(
			scheduler.wait(15_000).then(() => {
				if (this.ctx.container?.running) this.ctx.container.signal(15);
			}),
		);
		return response ?? json({ state: "stopping" });
	}

	private async waitForHealth(): Promise<void> {
		const port = this.ctx.container!.getTcpPort(PORT);
		for (let attempt = 0; attempt < 300; attempt++) {
			try {
				const response = await port.fetch("http://container/health", {
					signal: AbortSignal.timeout(1000),
				});
				await response.body?.cancel();
				if (response.ok) return;
			} catch {
				// Not listening yet: Chromium and PipeWire take a few seconds.
			}
			await scheduler.wait(200);
		}
		throw new Error(`the agent did not answer on port ${PORT}`);
	}

	private observeExit(): void {
		if (this.monitoring) return;
		this.monitoring = this.ctx
			.container!.monitor()
			.then(() => console.log("agent exited: meeting over"))
			.catch((error: unknown) => console.error("agent failed:", error))
			.finally(() => {
				this.monitoring = undefined;
			});
		this.ctx.waitUntil(this.monitoring);
	}
}

function modelKey(env: Env): Record<string, string> {
	if (env.ELEVENLABS_AGENT_ID) {
		return {
			ELEVENLABS_AGENT_ID: env.ELEVENLABS_AGENT_ID,
			...(env.ELEVENLABS_API_KEY ? { ELEVENLABS_API_KEY: env.ELEVENLABS_API_KEY } : {}),
			...(env.ELEVENLABS_OUTPUT_FORMAT
				? { ELEVENLABS_OUTPUT_FORMAT: env.ELEVENLABS_OUTPUT_FORMAT }
				: {}),
		};
	}
	if (env.AI_GATEWAY_API_KEY) return { AI_GATEWAY_API_KEY: env.AI_GATEWAY_API_KEY };
	if (env.OPENAI_API_KEY) return { OPENAI_API_KEY: env.OPENAI_API_KEY };
	throw new Error("set ELEVENLABS_AGENT_ID, AI_GATEWAY_API_KEY or OPENAI_API_KEY");
}

function authorized(request: Request, env: Env): boolean {
	const header = request.headers.get("Authorization") ?? "";
	const expected = `Bearer ${env.JOIN_TOKEN}`;
	if (!env.JOIN_TOKEN || header.length !== expected.length) return false;
	// Constant-time compare, so the token can't be guessed byte by byte.
	const a = new TextEncoder().encode(header);
	const b = new TextEncoder().encode(expected);
	return crypto.subtle.timingSafeEqual(a, b);
}

function isTeamsLink(link: string): boolean {
	try {
		const url = new URL(link);
		return (
			url.protocol === "https:" &&
			TEAMS_HOSTS.some((host) => url.hostname === host || url.hostname.endsWith(`.${host}`))
		);
	} catch {
		return false;
	}
}

function json(value: unknown, status = 200): Response {
	return Response.json(value, { status });
}
