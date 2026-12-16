using System;
using System.Drawing;
using System.Windows.Forms;
using System.IO;
using System.Linq;
using System.Text;
class Board : Form {
 TextBox body=new TextBox();
 PictureBox art=new PictureBox();
 Label caption=new Label();
 string id;
 public Board(string take) {
  id=take;
  FormBorderStyle=FormBorderStyle.None;
  StartPosition=FormStartPosition.Manual;
  Bounds=new Rectangle(707,302,506,176);
  BackColor=Color.White; TopMost=true; Text="Atlas Notes";
  caption.Text="Atlas     /     Release notes";caption.SetBounds(20,15,470,28);
  caption.Font=new Font("Segoe UI",12,FontStyle.Bold);
  caption.ForeColor=Color.FromArgb(31,43,66);Controls.Add(caption);
  body.SetBounds(21,53,462,103);body.Multiline=true;body.BorderStyle=BorderStyle.None;
  body.Font=new Font("Segoe UI",13);body.ForeColor=Color.FromArgb(43,56,78);
  body.BackColor=Color.FromArgb(246,248,251);Controls.Add(body);
  art.SetBounds(22,46,118,118);art.SizeMode=PictureBoxSizeMode.Zoom;Controls.Add(art);art.Visible=false;
  foreach(Control c in new Control[]{this,body,caption,art}){
   c.AllowDrop=true;
   c.DragEnter+=(s,e)=>{e.Effect=DragDropEffects.Copy;body.BackColor=Color.FromArgb(230,240,254);};
   c.DragLeave+=(s,e)=>body.BackColor=Color.FromArgb(246,248,251);
   c.DragDrop+=Receive;
  }
 }
 void Receive(object sender,DragEventArgs e){
  e.Effect=DragDropEffects.Copy;body.BackColor=Color.FromArgb(246,248,251);
  if(e.Data.GetDataPresent(DataFormats.FileDrop)){
   string[] paths=(string[])e.Data.GetData(DataFormats.FileDrop);
   string dir=Path.Combine("receipts",id);Directory.CreateDirectory(dir);
   foreach(var path in paths){
    if(Directory.Exists(path)){Directory.CreateDirectory(Path.Combine(dir,Path.GetFileName(path)));continue;}
    File.Copy(path,Path.Combine(dir,Path.GetFileName(path)),true);
   }
   if(Path.GetExtension(paths[0])==".png"){
    art.Image=new Bitmap(paths[0]);art.Visible=true;body.SetBounds(157,58,325,91);
    body.Text="PNG image\r\n"+art.Image.Width+" × "+art.Image.Height;
   }else if(id.StartsWith("attach"))body.Text="Text attachment   ·   UTF-8\r\n"+File.ReadAllText(paths[0]);
   else body.Text=String.Join("\r\n",paths.Select(p=>Path.GetFileName(p)));
  }else if(e.Data.GetDataPresent(DataFormats.UnicodeText)){
   body.SelectedText=(string)e.Data.GetData(DataFormats.UnicodeText);
  }else return;
  File.WriteAllText(Path.Combine("receipts",id+".log"),body.Text);
 }
 [STAThread] static void Main(string[] args){Application.EnableVisualStyles();Application.Run(new Board(args[0]));}
}
