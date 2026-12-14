using System;
using System.Windows.Forms;
using System.Drawing;
class AtlasPad {
 [STAThread] static void Main(){
  var f=new Form {Text="AtlasPad",BackColor=Color.White,StartPosition=FormStartPosition.Manual,Location=new Point(756,290),ClientSize=new Size(408,80),FormBorderStyle=FormBorderStyle.None, TopMost=true};
  f.Controls.Add(new Label {Text="AtlasPad",Font=new Font("Segoe UI",11,FontStyle.Bold),Location=new Point(15,7),Size=new Size(370,25)});
  f.Controls.Add(new TextBox {Text="Project notes",Location=new Point(17,40),Width=370,Font=new Font("Segoe UI",12),BorderStyle=BorderStyle.None});
  var t=new Timer {Interval=13500};
  t.Tick+=(a,b)=>f.Close();t.Start();Application.Run(f);
 }
}
