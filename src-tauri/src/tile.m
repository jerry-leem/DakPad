#import <Cocoa/Cocoa.h>

@interface DakTile : NSView
@property(strong) NSColor *paper;
@end

@implementation DakTile
static unichar foldKey = 'e';
void dak_fold_key(unsigned char key) { foldKey = key; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event {
  return YES;
}
- (BOOL)acceptsFirstResponder {
  return YES;
}

- (void)expand {
  // The Tauri close request for a tile restores its editor.
  [self.window.delegate windowShouldClose:self.window];
}

- (void)mouseDown:(NSEvent *)event {
  if (event.clickCount == 2) {
    [self expand];
  } else {
    [self.window performWindowDragWithEvent:event];
  }
}

- (BOOL)performKeyEquivalent:(NSEvent *)event {
  if ((event.modifierFlags & NSEventModifierFlagCommand) &&
      !(event.modifierFlags &
        (NSEventModifierFlagOption | NSEventModifierFlagShift |
         NSEventModifierFlagControl)) &&
      event.charactersIgnoringModifiers.length == 1 &&
      [event.charactersIgnoringModifiers.lowercaseString characterAtIndex:0] ==
          foldKey) {
    [self expand];
    return YES;
  }
  return [super performKeyEquivalent:event];
}

- (void)drawRect:(NSRect)rect {
  [self.paper setFill];
  NSRectFill(self.bounds);
  [[NSColor colorWithWhite:0 alpha:0.13] setFill];
  CGFloat w = NSWidth(self.bounds);
  CGFloat fold = round(w * .28);
  NSBezierPath *corner = [NSBezierPath bezierPath];
  [corner moveToPoint:NSMakePoint(w - fold, 0)];
  [corner lineToPoint:NSMakePoint(w - fold, fold)];
  [corner lineToPoint:NSMakePoint(w, fold)];
  [corner closePath];
  [corner fill];
}
@end

void dak_install_tile(NSWindow *window, unsigned int rgb) {
  DakTile *tile = [[DakTile alloc] initWithFrame:window.contentView.bounds];
  tile.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
  tile.paper = [NSColor colorWithSRGBRed:(rgb >> 16) / 255.0
                                   green:((rgb >> 8) & 255) / 255.0
                                    blue:(rgb & 255) / 255.0
                                   alpha:1];
  [window.contentView addSubview:tile];
  [window makeFirstResponder:tile];
}
