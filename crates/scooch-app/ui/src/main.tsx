import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from '~/App';
import { backend } from '~/backend';
import type { View } from '~/backend/types';
import '~/styles/app.css';

const WAIT = 40;

let first: View | null = null;
const later = backend.view().then(
  (seen) => (first = seen),
  () => null
);
await Promise.race([later, new Promise((done) => window.setTimeout(done, WAIT))]);

const root = document.getElementById('root');
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App backend={backend} first={first} later={later} />
    </StrictMode>
  );
}
