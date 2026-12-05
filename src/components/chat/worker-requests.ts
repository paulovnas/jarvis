import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { libraryError } from "@/core/library";

export async function answerWorkerRequest(conversationId: string, agentId: string, command: string, args: Record<string, unknown>) {
  try {
    await invoke(command, { conversationId, agentId, ...args });
    return true;
  } catch (cause) {
    toast.error(libraryError(cause, "Não foi possível responder ao agente."));
    return false;
  }
}
