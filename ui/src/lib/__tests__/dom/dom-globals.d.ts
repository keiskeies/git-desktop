/**
 * Minimal ambient declaration for the `jsdom` package as used by domFixture.tsx.
 * The project intentionally adds no new dependencies, so @types/jsdom is not
 * installed; this covers exactly the surface the fixture touches.
 */
declare module 'jsdom' {
  export interface JSDOMOptions {
    url?: string;
    pretendToBeVisual?: boolean;
  }
  export class JSDOM {
    constructor(html?: string, options?: JSDOMOptions);
    readonly window: any;
  }
}
