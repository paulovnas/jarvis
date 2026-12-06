import { Layers } from "lucide-react";
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";

export function EmptyWorkspace() {
  return <div className="flex min-h-0 flex-1 items-center justify-center p-6"><Empty className="max-w-lg"><EmptyHeader><EmptyMedia variant="icon" className="border border-onedark-cyan/25 bg-onedark-cyan/10 text-onedark-cyan"><Layers /></EmptyMedia><EmptyTitle>Seu próximo projeto começa aqui</EmptyTitle><EmptyDescription>Use Adicionar projeto na barra lateral para escolher uma pasta.</EmptyDescription></EmptyHeader></Empty></div>;
}
