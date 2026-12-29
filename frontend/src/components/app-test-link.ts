// The script of <app-test-link>: shows it in a browser on Android.
import { onAndroid } from '../lib/app-test.ts';
import { AppTestLinkComponent } from './app-test-link.html';

export class AppTestLink extends AppTestLinkComponent {
  connected() { this.state.here = onAndroid(); }
}
