import { TriangleAlert } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { api } from './api';
import { useMutation } from './hooks';
import { olderDaemon } from './model';
import { ErrorNotice, Pending } from './shared';
import type { StatusView } from './types';

/** The header's warning when the Daemon still runs an older release than this app. A linked Machine that speaks another version says so on the Machines screen. */
export function VersionNotices({ status, app }: { status: StatusView; app: string }) {
  const restart = useMutation(undefined, 'Daemon not restarted');
  const daemon = olderDaemon(status, app);
  if (!daemon) return null;
  return <Alert variant="warning" role="status">
    <TriangleAlert /><AlertTitle>The Daemon still runs {daemon}</AlertTitle>
    <AlertDescription className="min-w-0">
      This app is {app}. Restart the Daemon so it runs the same release.
      <div><Button variant="outline" size="sm" disabled={restart.pending} onClick={() => void restart.run(api.restartDaemon)}><Pending pending={restart.pending}>Restart Daemon</Pending></Button></div>
      <ErrorNotice error={restart.error && `${restart.error}. If you started the Daemon in a terminal, stop it there and run sk1ll daemon again.`} />
    </AlertDescription>
  </Alert>;
}
