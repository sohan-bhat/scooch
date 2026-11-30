import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from '~/App';
import { backend } from '~/backend';
import '~/styles/app.css';

const root = document.getElementById('root');
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App backend={backend} />
    </StrictMode>
  );
}
