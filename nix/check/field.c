// The text field `task check` dictates into: a GTK 4 text view that adds a line to LOG each time
// its text changes, the time (monotonic, in microseconds) and all it then holds, escaped.
//
// Usage: check-field TITLE LOG
#include <gtk/gtk.h>
#include <stdio.h>

static void changed(GtkTextBuffer *text, gpointer log) {
  GtkTextIter from, to;
  gtk_text_buffer_get_bounds(text, &from, &to);
  char *held = gtk_text_buffer_get_text(text, &from, &to, TRUE);
  char *line = g_strescape(held, NULL);
  fprintf(log, "%" G_GINT64_FORMAT " %s\n", g_get_monotonic_time(), line);
  fflush(log);
  g_free(line);
  g_free(held);
}

int main(int argc, char **argv) {
  FILE *log = argc == 3 ? fopen(argv[2], "w") : NULL;
  if (!log) {
    fprintf(stderr, "usage: check-field TITLE LOG\n");
    return 2;
  }
  g_set_prgname(argv[1]);
  gtk_init();
  GtkWidget *window = gtk_window_new();
  GtkWidget *field = gtk_text_view_new();
  gtk_window_set_title(GTK_WINDOW(window), argv[1]);
  gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(field), GTK_WRAP_WORD);
  gtk_window_set_child(GTK_WINDOW(window), field);
  g_signal_connect(gtk_text_view_get_buffer(GTK_TEXT_VIEW(field)), "changed",
                   G_CALLBACK(changed), log);
  gtk_window_present(GTK_WINDOW(window));
  gtk_widget_grab_focus(field);
  while (g_list_model_get_n_items(gtk_window_get_toplevels()) > 0)
    g_main_context_iteration(NULL, TRUE);
  return 0;
}
