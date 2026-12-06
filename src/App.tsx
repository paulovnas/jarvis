import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { BootstrapResourcesProvider } from "@/components/bootstrap/BootstrapResourcesProvider";
import { MutiraLogo } from "@/components/MutiraLogo";
import { TitleBar } from "@/components/layout/TitleBar";
import { TextContextMenu } from "@/components/TextContextMenu";
import { StatusBar } from "@/components/layout/StatusBar";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Progress } from "@/components/ui/progress";
import { Toaster } from "@/components/ui/sonner";
import { HomeSkeleton } from "@/components/layout/LoadingSkeletons";
import { DesktopLayoutProvider } from "@/components/layout/DesktopLayoutProvider";
import { CoreGate } from "@/components/core/CoreGate";
import { InstalledReleaseDialog } from "@/components/layout/InstalledReleaseDialog";
import { AppExitDialog } from "@/components/layout/AppExitDialog";
import {
  type AppConfig,
  type BootstrapResources,
} from "@/core/bootstrap";
import { initialBootstrapProgress, type BootstrapProgressState } from "@/core/bootstrap-state";
import { useNotificationFeedback } from "@/hooks/use-notification-feedback";
import type { ExecutionChoice } from "@/core/executors";
import { migrateBots, readBots, type BotsSnapshot } from "@/core/bots";

const loadHome = () => import("@/components/layout/Home");
const LazyHome = lazy(loadHome);
const BootstrapScreen = lazy(() => import("@/components/bootstrap/BootstrapScreen").then(module => ({ default: module.BootstrapScreen })));
const Onboarding = lazy(() => import("@/components/onboarding/Onboarding").then(module => ({ default: module.Onboarding })));

type BootstrapState =
  | { status: "loading"; steps: BootstrapProgressState }
  | { status: "error"; steps: BootstrapProgressState }
  | { status: "onboarding"; saving: boolean; steps: BootstrapProgressState }
  | { status: "migration"; error?: string }
  | { status: "home"; resources: BootstrapResources; bots: BotsSnapshot };

function BootstrapFallback() {
  return <main role="status" aria-label="Iniciando o Mutira" className="dark flex min-h-0 flex-1 items-center justify-center bg-background"><div className="flex flex-col items-center gap-3"><MutiraLogo className="size-14 opacity-80" /><span className="micro-label text-muted-foreground">Preparando ambiente</span></div></main>;
}

function bootstrapScreen(steps: BootstrapProgressState) {
  return <Suspense fallback={<BootstrapFallback />}><BootstrapScreen steps={steps} /></Suspense>;
}

export function App() {
  useNotificationFeedback();
  useEffect(() => {
    // Suppress the WebView menu without stopping our scoped context-menu triggers.
    const preventNativeMenu = (event: MouseEvent) => event.preventDefault();
    document.addEventListener("contextmenu", preventNativeMenu);
    return () => document.removeEventListener("contextmenu", preventNativeMenu);
  }, []);
  const [bootstrap, setBootstrap] = useState<BootstrapState>({
    status: "loading",
    steps: initialBootstrapProgress(),
  });
  const bootstrapRequest = useRef(0);
  const initialLoadStarted = useRef(false);
  const completionInFlight = useRef(false);

  const loadAppConfig = useCallback((knownConfig?: AppConfig) => {
    const requestId = ++bootstrapRequest.current;
    const steps = initialBootstrapProgress();
    setBootstrap({ status: "loading", steps });
    let bots: BotsSnapshot | undefined;
    let migrating = false;

    void import("@/core/bootstrap").then(({ loadAppBootstrap }) => loadAppBootstrap((event) => {
      if (requestId !== bootstrapRequest.current) return;
      setBootstrap((current) => current.status === "loading"
        ? { status: "loading", steps: { ...current.steps, [event.id]: event } }
        : current);
    }, knownConfig, async () => {
      bots = await readBots();
      if (bots.migration === "completed" || requestId !== bootstrapRequest.current) return;
      migrating = true;
      setBootstrap({ status: "migration" });
      bots = await migrateBots();
    }))
      .then(async ({ config, resources }) => {
        if (requestId !== bootstrapRequest.current) return;
        if (config.onboardingCompleted && resources && bots) {
          await loadHome();
          if (requestId === bootstrapRequest.current) setBootstrap({ status: "home", resources, bots });
          return;
        }
        setBootstrap((current) => ({
          status: "onboarding",
          saving: false,
          steps: current.status === "loading" ? current.steps : steps,
        }));
      })
      .catch((cause: unknown) => {
        if (requestId === bootstrapRequest.current) {
          if (migrating) {
            setBootstrap({ status: "migration", error: typeof cause === "string" ? cause : "Não foi possível concluir a migração local." });
            return;
          }
          setBootstrap((current) => ({
            status: "error",
            steps: current.status === "loading" ? current.steps : steps,
          }));
        }
      });
  }, []);

  useEffect(() => {
    if (initialLoadStarted.current) return;
    initialLoadStarted.current = true;
    loadAppConfig();
  }, [loadAppConfig]);

  const handleCompleteOnboarding = async (choice: ExecutionChoice) => {
    if (
      bootstrap.status !== "onboarding" ||
      bootstrap.saving ||
      completionInFlight.current
    ) {
      return;
    }

    completionInFlight.current = true;
    setBootstrap({ ...bootstrap, saving: true });

    try {
      const config = await invoke<AppConfig>("complete_onboarding", { choice });
      if (config.onboardingCompleted === true) {
        loadAppConfig(config);
        return;
      }
    } catch {
      // Keep the onboarding screen recoverable without exposing backend details.
    } finally {
      completionInFlight.current = false;
    }

    setBootstrap({ ...bootstrap, saving: false });
    toast.error("Não foi possível concluir o onboarding", {
      description: "Tente novamente.",
    });
  };

  const content = (() => {
    switch (bootstrap.status) {
      case "loading":
        return bootstrapScreen(bootstrap.steps);

      case "error":
        return (
          <main className="flex flex-1 items-center justify-center p-4 sm:p-6">
            <section
              role="alert"
              className="w-full max-w-md space-y-4 rounded-lg border border-[#e06c75]/40 bg-card p-6 text-center shadow-2xl shadow-black/30"
            >
              <div className="space-y-1">
                <h1 className="text-lg font-semibold text-foreground">
                  Não foi possível carregar o Mutira
                </h1>
                <p className="text-sm text-muted-foreground">
                  Verifique a configuração local e tente novamente.
                </p>
              </div>
              <Button
                type="button"
                onClick={() => loadAppConfig()}
                className="cursor-pointer"
              >
                Tentar novamente
              </Button>
            </section>
          </main>
        );

      case "home":
        return (
          <main className="flex min-h-0 min-w-0 flex-1">
            <Suspense fallback={<HomeSkeleton />}>
              <BootstrapResourcesProvider initial={bootstrap.resources}>
                <CoreGate><DesktopLayoutProvider><LazyHome initialBots={bootstrap.bots} /><InstalledReleaseDialog /></DesktopLayoutProvider></CoreGate>
              </BootstrapResourcesProvider>
            </Suspense>
          </main>
        );

      case "onboarding":
        return <Suspense fallback={bootstrapScreen(bootstrap.steps)}><Onboarding saving={bootstrap.saving} onComplete={handleCompleteOnboarding} /></Suspense>;
      case "migration":
        return <main className="dark grid min-h-0 flex-1 place-items-center bg-background p-6 text-foreground">
          <Card className="w-full max-w-md gap-4 p-6" role={bootstrap.error ? "alert" : "status"} aria-labelledby="bot-migration-title">
            <MutiraLogo className="size-10" />
            <h1 id="bot-migration-title" className="text-lg font-semibold">Preparando bots e grupos</h1>
            <p className="text-sm leading-relaxed text-muted-foreground">Os agentes serão convertidos em bots e os projetos em grupos. As configurações dos projetos serão migradas. Os chats e sessões anteriores serão apagados.</p>
            {bootstrap.error ? <><p className="text-sm text-destructive">{bootstrap.error}</p><Button className="cursor-pointer self-start" onClick={() => loadAppConfig()}>Retomar migração</Button></> : <Progress value={null} aria-label="Migrando dados locais" />}
          </Card>
        </main>;
    }
  })();

  return (
    <TextContextMenu><div className="flex h-dvh min-h-0 flex-col overflow-hidden bg-background text-foreground font-sans">
      <TitleBar />
      {content}
      {bootstrap.status !== "home" && <StatusBar passive />}
      <AppExitDialog />
      {/* Global Toast Notification Provider */}
      <Toaster position="top-center" richColors />
    </div></TextContextMenu>
  );
}


export default App;
